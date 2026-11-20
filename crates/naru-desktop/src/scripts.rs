//! The Library's Scripts tab (task 2911): `library/scripts` and a detached
//! run's pane, `library/scripts/runs/<id>`, the port of
//! `frontend/src/pages/ScriptsView.tsx` and `components/ScriptRunPane.tsx`.
//!
//! The pure parts are ports of `scriptDraft.ts` (the authoring form and the
//! generated run form) and `scriptRun.ts` (labels, states, the log's time
//! base), unit tested below.
//!
//! The list, the authoring writes and the stored runs are `core`
//! (`Store::list_scripts`, `create_script`, `update_script`, `delete_script`,
//! `list_script_runs`, `get_script_run`), on the data thread. A run is owned by
//! serve (its `script_runs` registry pumps the process and buffers its
//! output), so starting one (`POST /api/scripts/{id}/run/detach`), following
//! its output (`GET /api/script-runs/{id}/stream`, NDJSON, replay then follow)
//! and stopping it (`POST /api/script-runs/{id}/stop`) go over HTTP like live.
//! Serve being down shows in `scripts-run-unavailable`; the list, the forms
//! and the stored runs still work.
//!
//! Times are shown in UTC (the stored stamps' own text), where the web shows
//! local time; the elapsed clock of a running run is computed on each draw, not
//! ticked.

use crate::library::{META, act, card, group};
use crate::panels::tagged;
use crate::prefs::{
    button, code_text, error_label, heading_h, label, line_input, muted, switch, textarea,
};
use crate::serve::Serve;
use crate::{Main, route, theme};
use futures::StreamExt;
use futures::channel::mpsc;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, InteractiveElement, IntoElement,
    ParentElement, Role, StatefulInteractiveElement, Styled, Subscription, WeakEntity, Window, div,
    px,
};
use gpui_component::ActiveTheme;
use gpui_component::input::{InputEvent, InputState, TextareaState};
use naru::core::{
    Project, Script, ScriptArg, ScriptArgKind, ScriptPatch, ScriptRunEvent, ScriptRunRecord,
    ScriptRunStatus, ScriptStream,
};
use serde_json::json;
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// How many of a script's runs the list offers to reopen.
pub const RUNS_SHOWN: usize = 5;

/// Longest allowed argument name (`SCRIPT_ARG_NAME_MAX`).
pub const ARG_NAME_MAX: usize = 64;

/// The four kinds, in the order the authoring form offers them.
pub const ARG_KINDS: [ScriptArgKind; 4] = [
    ScriptArgKind::Text,
    ScriptArgKind::Number,
    ScriptArgKind::Bool,
    ScriptArgKind::Choice,
];

// --- pure: scriptDraft.ts, the authoring form --------------------------------

/// One declared argument, mid-edit; `choices` is the raw comma-separated text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArgDraft {
    pub name: String,
    pub label: String,
    pub kind: ScriptArgKind,
    pub required: bool,
    pub default: String,
    pub choices: String,
}

/// The whole create / edit form; `project_id` is `""` for a global script.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScriptDraft {
    pub name: String,
    pub description: String,
    pub project_id: String,
    pub body: String,
    pub args: Vec<ArgDraft>,
}

pub fn empty_arg() -> ArgDraft {
    ArgDraft {
        name: String::new(),
        label: String::new(),
        kind: ScriptArgKind::Text,
        required: false,
        default: String::new(),
        choices: String::new(),
    }
}

/// The comma-separated choices box as a list: trimmed, blanks dropped.
pub fn parse_choices(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(str::trim)
        .filter(|c| !c.is_empty())
        .map(String::from)
        .collect()
}

pub fn arg_draft_from(arg: &ScriptArg) -> ArgDraft {
    ArgDraft {
        name: arg.name.clone(),
        label: arg.label.clone().unwrap_or_default(),
        kind: arg.kind,
        required: arg.required,
        default: arg.default.clone().unwrap_or_default(),
        choices: arg.choices.clone().unwrap_or_default().join(", "),
    }
}

pub fn script_draft_from(script: Option<&Script>) -> ScriptDraft {
    match script {
        None => ScriptDraft {
            name: String::new(),
            description: String::new(),
            project_id: String::new(),
            body: String::new(),
            args: Vec::new(),
        },
        Some(s) => ScriptDraft {
            name: s.name.clone(),
            description: s.description.clone().unwrap_or_default(),
            project_id: s.project_id.map(|p| p.to_string()).unwrap_or_default(),
            body: s.body.clone(),
            args: s.args.iter().map(arg_draft_from).collect(),
        },
    }
}

/// The error this argument name would earn from `validate_script_args`.
pub fn arg_name_error(name: &str) -> Option<String> {
    if name.is_empty() {
        return Some("an argument needs a name".to_string());
    }
    if name.len() > ARG_NAME_MAX {
        return Some(format!(
            "an argument name is at most {ARG_NAME_MAX} characters"
        ));
    }
    let mut chars = name.chars();
    let head = chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_');
    if !head || !chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
        return Some(format!(
            "invalid argument name \"{name}\": use ^[A-Za-z_][A-Za-z0-9_-]*$"
        ));
    }
    None
}

/// The env-var key two names collide on (`a-b` and `A_B` are one variable).
fn env_key(name: &str) -> String {
    name.to_ascii_uppercase().replace('-', "_")
}

/// The error one argument row earns on its own: the name rule and the choices
/// rule (a `choice` needs a list, no other kind may carry one).
pub fn arg_error(arg: &ArgDraft) -> Option<String> {
    if let Some(e) = arg_name_error(&arg.name) {
        return Some(e);
    }
    let choices = parse_choices(&arg.choices);
    if arg.kind == ScriptArgKind::Choice && choices.is_empty() {
        return Some(format!(
            "argument \"{}\" is a choice and needs a non-empty choices list",
            arg.name
        ));
    }
    if arg.kind != ScriptArgKind::Choice && !choices.is_empty() {
        return Some(format!(
            "argument \"{}\" is a {} and may not carry choices",
            arg.name,
            arg.kind.as_str()
        ));
    }
    None
}

/// The first error across the argument list, uniqueness included.
pub fn args_error(args: &[ArgDraft]) -> Option<String> {
    let mut seen = std::collections::HashSet::new();
    for arg in args {
        if let Some(e) = arg_error(arg) {
            return Some(e);
        }
        if !seen.insert(env_key(&arg.name)) {
            return Some(format!(
                "duplicate argument name \"{}\": names are unique within a script",
                arg.name
            ));
        }
    }
    None
}

/// The first error the whole form earns, or `None` when it can save. A name
/// already taken is a `conflict` only the db can answer.
pub fn script_draft_error(draft: &ScriptDraft) -> Option<String> {
    if draft.name.trim().is_empty() {
        return Some("a script needs a name".to_string());
    }
    if draft.body.trim().is_empty() {
        return Some("a script needs a body".to_string());
    }
    args_error(&draft.args)
}

pub fn is_savable(draft: &ScriptDraft) -> bool {
    script_draft_error(draft).is_none()
}

/// One drafted argument as a `ScriptArg`: empty optional text is `None`, and
/// `choices` is a list only for a `choice`.
pub fn arg_from(draft: &ArgDraft) -> ScriptArg {
    ScriptArg {
        name: draft.name.clone(),
        label: (!draft.label.trim().is_empty()).then(|| draft.label.trim().to_string()),
        kind: draft.kind,
        required: draft.required,
        default: (!draft.default.is_empty()).then(|| draft.default.clone()),
        choices: (draft.kind == ScriptArgKind::Choice).then(|| parse_choices(&draft.choices)),
    }
}

/// The create / patch body for a draft: the body verbatim (it is shell
/// source), the name and description trimmed.
#[derive(Clone, Debug, PartialEq)]
pub struct ScriptPayload {
    pub project_id: Option<i64>,
    pub name: String,
    pub description: Option<String>,
    pub body: String,
    pub args: Vec<ScriptArg>,
}

pub fn script_payload(draft: &ScriptDraft) -> ScriptPayload {
    ScriptPayload {
        project_id: draft.project_id.parse().ok(),
        name: draft.name.trim().to_string(),
        description: (!draft.description.trim().is_empty())
            .then(|| draft.description.trim().to_string()),
        body: draft.body.clone(),
        args: draft.args.iter().map(arg_from).collect(),
    }
}

/// The patch an edit sends: every field, as the web's `updateScript`.
pub fn script_patch(p: ScriptPayload) -> ScriptPatch {
    ScriptPatch {
        project_id: Some(p.project_id),
        name: Some(p.name),
        description: Some(p.description),
        body: Some(p.body),
        args: Some(p.args),
    }
}

/// Whether the form differs from what the db holds (`isDirty`), compared on
/// the payload so whitespace it strips never reads as a change.
pub fn is_dirty(script: Option<&Script>, draft: &ScriptDraft) -> bool {
    let next = script_payload(draft);
    match script {
        None => {
            !next.name.is_empty()
                || next.description.is_some()
                || !next.body.is_empty()
                || next.project_id.is_some()
                || !next.args.is_empty()
        }
        Some(s) => {
            next.name != s.name
                || next.description != s.description
                || next.body != s.body
                || next.project_id != s.project_id
                || next.args != s.args
        }
    }
}

// --- pure: scriptDraft.ts, the run form --------------------------------------

/// One string per declared argument, keyed by name; blank is "not supplied".
pub type ValueDraft = BTreeMap<String, String>;

/// The run form as it opens: each argument at its default; a `bool` with none
/// starts `"false"`.
pub fn value_draft_from(script: &Script) -> ValueDraft {
    script
        .args
        .iter()
        .map(|a| {
            let v = a.default.clone().unwrap_or_else(|| {
                if a.kind == ScriptArgKind::Bool {
                    "false".to_string()
                } else {
                    String::new()
                }
            });
            (a.name.clone(), v)
        })
        .collect()
}

/// The form restored from a stored run: the script's defaults overlaid with
/// the values that run was given, walking only the arguments declared now.
pub fn value_draft_from_run(script: &Script, values: &BTreeMap<String, String>) -> ValueDraft {
    let mut draft = value_draft_from(script);
    for arg in &script.args {
        if let Some(given) = values.get(&arg.name) {
            draft.insert(arg.name.clone(), given.clone());
        }
    }
    draft
}

/// The error this value earns from `validate_values`, or `None`. A blank is
/// "not supplied", an error only for a required argument with no default.
pub fn value_error(arg: &ScriptArg, raw: &str) -> Option<String> {
    if raw.is_empty() {
        return (arg.required && arg.default.is_none())
            .then(|| format!("\"{}\" is required", arg.name));
    }
    match arg.kind {
        ScriptArgKind::Number if raw.trim().parse::<f64>().is_err() => {
            Some(format!("\"{}\" must be a number", arg.name))
        }
        ScriptArgKind::Choice
            if !arg
                .choices
                .as_ref()
                .is_some_and(|c| c.iter().any(|c| c == raw)) =>
        {
            Some(format!(
                "\"{}\" must be one of {}",
                arg.name,
                arg.choices.clone().unwrap_or_default().join(", ")
            ))
        }
        _ => None,
    }
}

/// Whether every filled box is valid and nothing required is missing.
pub fn is_runnable(args: &[ScriptArg], draft: &ValueDraft) -> bool {
    args.iter()
        .all(|a| value_error(a, draft.get(&a.name).map_or("", String::as_str)).is_none())
}

/// The `values` to POST: the filled boxes only, declared names only.
pub fn values_for(args: &[ScriptArg], draft: &ValueDraft) -> BTreeMap<String, String> {
    args.iter()
        .filter_map(|a| {
            let raw = draft.get(&a.name)?;
            (!raw.is_empty()).then(|| (a.name.clone(), raw.clone()))
        })
        .collect()
}

// --- pure: scriptRun.ts ------------------------------------------------------

/// Days since 1970-01-01 of a civil date (Howard Hinnant's algorithm).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

/// Epoch seconds of a store stamp (`YYYY-MM-DD HH:MM:SS`, UTC), `None` for
/// text of any other shape.
pub fn parse_stamp(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    let ok = b.len() == 19
        && b[4] == b'-'
        && b[7] == b'-'
        && (b[10] == b' ' || b[10] == b'T')
        && b[13] == b':'
        && b[16] == b':'
        && [0, 1, 2, 3, 5, 6, 8, 9, 11, 12, 14, 15, 17, 18]
            .iter()
            .all(|&i| b[i].is_ascii_digit());
    if !ok {
        return None;
    }
    let n = |a: usize, z: usize| s[a..z].parse::<i64>().ok();
    let (y, mo, d) = (n(0, 4)?, n(5, 7)?, n(8, 10)?);
    let (h, mi, sec) = (n(11, 13)?, n(14, 16)?, n(17, 19)?);
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || sec > 60 {
        return None;
    }
    Some(days_from_civil(y, mo, d) * 86400 + h * 3600 + mi * 60 + sec)
}

/// A running clock: `mm:ss`, or `h:mm:ss` past an hour.
pub fn format_elapsed(ms: i64) -> String {
    let total = ms.max(0) / 1000;
    let (h, m, s) = (total / 3600, (total % 3600) / 60, total % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

/// A finished run's length: `0.8s`, `12.3s`, `4m 05s`.
pub fn format_duration(ms: i64) -> String {
    if ms < 60_000 {
        return format!("{:.1}s", ms.max(0) as f64 / 1000.0);
    }
    let total = ms / 1000;
    format!("{}m {:02}s", total / 60, total % 60)
}

/// `HH:MM:SS` (UTC) of an epoch instant.
pub fn format_clock(epoch_secs: i64) -> String {
    let t = epoch_secs.rem_euclid(86400);
    format!("{:02}:{:02}:{:02}", t / 3600, (t % 3600) / 60, t % 60)
}

/// The word for a run: its status, except a `finished` row with no exit code
/// reads `failed` (finished is the word for "an exit status was collected").
pub fn run_state(run: &ScriptRunRecord) -> &'static str {
    match run.status {
        ScriptRunStatus::Finished if run.exit_code.is_none() => "failed",
        s => s.as_str(),
    }
}

/// How long the run has been going or took, in ms; `None` for stamps that do
/// not parse. Never negative.
pub fn run_elapsed_ms(run: &ScriptRunRecord, now_secs: i64) -> Option<i64> {
    let started = parse_stamp(&run.started_at)?;
    let ended = run
        .ended_at
        .as_deref()
        .and_then(parse_stamp)
        .unwrap_or(now_secs);
    Some((ended - started).max(0) * 1000)
}

/// The newest run of `script_id` still going.
pub fn active_run(runs: &[ScriptRunRecord], script_id: i64) -> Option<&ScriptRunRecord> {
    runs.iter()
        .filter(|r| r.script_id == script_id && r.status == ScriptRunStatus::Running)
        .max_by_key(|r| r.id)
}

/// One script's runs, newest first, at most `limit`.
pub fn runs_for_script(
    runs: &[ScriptRunRecord],
    script_id: i64,
    limit: usize,
) -> Vec<&ScriptRunRecord> {
    let mut mine: Vec<&ScriptRunRecord> =
        runs.iter().filter(|r| r.script_id == script_id).collect();
    mine.sort_by_key(|r| std::cmp::Reverse(r.id));
    mine.truncate(limit);
    mine
}

/// A run's one-line label: `14:03:22 · exit 0 · 0.8s`, or `14:03:22 ·
/// running · 01:12` for a live one.
pub fn format_run_label(run: &ScriptRunRecord, now_secs: i64) -> String {
    let state = run_state(run);
    let verb = if state == "finished" {
        format!("exit {}", run.exit_code.unwrap_or_default())
    } else {
        state.to_string()
    };
    let clock =
        parse_stamp(&run.started_at).map_or_else(|| format!("run {}", run.id), format_clock);
    match run_elapsed_ms(run, now_secs) {
        None => format!("{clock} · {verb}"),
        Some(ms) if run.status == ScriptRunStatus::Running => {
            format!("{clock} · {verb} · {}", format_elapsed(ms))
        }
        Some(ms) => format!("{clock} · {verb} · {}", format_duration(ms)),
    }
}

/// A value as the CLI would need it typed: bare when plainly a word, else
/// single-quoted. Display only.
fn shell_word(s: &str) -> String {
    let plain = !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "_./:=@%+-".contains(c));
    if plain {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

/// The run as the equivalent CLI call: `release --set version=0.30.0`.
pub fn command_line(name: &str, values: &BTreeMap<String, String>) -> String {
    let mut parts = vec![shell_word(name)];
    parts.extend(
        values
            .iter()
            .map(|(k, v)| format!("--set {}", shell_word(&format!("{k}={v}")))),
    );
    parts.join(" ")
}

/// Where a script runs, for display: the workspace, or its project's folder.
pub fn cwd_for(script: &Script, projects: &[Project]) -> String {
    match script.project_id {
        None => naru::core::config::workspace_dir()
            .to_string_lossy()
            .into_owned(),
        Some(id) => projects
            .iter()
            .find(|p| p.id == id)
            .and_then(|p| p.local_path.clone())
            .unwrap_or_else(|| format!("project {id} (no folder)")),
    }
}

/// The workspace folder with the home directory written `~`, as the web's
/// intro writes `~/.mesa/workspace`.
fn workspace_shown() -> String {
    let dir = naru::core::config::workspace_dir();
    match std::env::var_os("HOME").and_then(|h| dir.strip_prefix(h).ok().map(|r| r.to_owned())) {
        Some(rest) => format!("~/{}", rest.display()),
        None => dir.display().to_string(),
    }
}

/// One log line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogLine {
    pub stream: ScriptStream,
    /// Milliseconds since the run started.
    pub t: u64,
    pub text: String,
}

/// One NDJSON line as an event, `None` for anything that is not one.
pub fn parse_event(line: &str) -> Option<ScriptRunEvent> {
    serde_json::from_str(line).ok()
}

// --- state -------------------------------------------------------------------

struct ArgRow {
    name: Entity<InputState>,
    label: Entity<InputState>,
    default: Entity<InputState>,
    choices: Entity<InputState>,
    kind: ScriptArgKind,
    required: bool,
    _subs: Vec<Subscription>,
}

/// The create / edit form of a script.
struct ScriptForm {
    /// `None` for a new script.
    editing: Option<i64>,
    project_id: String,
    name: Entity<InputState>,
    description: Entity<InputState>,
    body: Entity<TextareaState>,
    args: Vec<ArgRow>,
    error: Option<String>,
    saving: bool,
    _subs: Vec<Subscription>,
}

/// The run form generated from a script's declared arguments.
struct RunForm {
    script_id: i64,
    /// Text and number arguments.
    inputs: HashMap<String, Entity<InputState>>,
    /// Bool and choice arguments (a blank choice is "not supplied").
    picks: BTreeMap<String, String>,
    error: Option<String>,
    unavailable: Option<String>,
    starting: bool,
    _subs: Vec<Subscription>,
}

/// What the stream thread sends.
enum StreamMsg {
    Event(ScriptRunEvent),
    /// The body ended or could not be read.
    Ended(Result<(), String>),
}

/// Stops the stream thread when dropped.
struct Cancel(Arc<AtomicBool>);

impl Drop for Cancel {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

/// The run on screen.
struct RunPane {
    id: i64,
    /// Bumped per pane, so a message of an earlier one is dropped.
    generation: u64,
    /// `None` while loading.
    record: Option<Result<ScriptRunRecord, String>>,
    lines: Vec<LogLine>,
    /// A failed stream (serve unreachable, the route refused).
    unavailable: Option<String>,
    /// The stream's own `error` event.
    stream_error: Option<String>,
    stopping: bool,
    error: Option<String>,
    _cancel: Cancel,
}

/// What `Main` holds for the Scripts tab.
#[derive(Default)]
pub struct Scripts {
    /// `None` until the first load answers.
    scripts: Option<Result<Vec<Script>, String>>,
    runs: Vec<ScriptRunRecord>,
    load_error: Option<String>,
    error: Option<String>,
    form: Option<ScriptForm>,
    /// The script whose delete is armed.
    armed: Option<i64>,
    /// The script whose run form is open with no run started yet.
    opening: Option<i64>,
    run_form: Option<RunForm>,
    pane: Option<RunPane>,
    next_generation: u64,
}

impl Scripts {
    /// How many scripts the list holds; `None` while loading or failed.
    pub fn count(&self) -> Option<usize> {
        self.scripts.as_ref()?.as_ref().ok().map(Vec::len)
    }

    pub fn scripts(&self) -> &[Script] {
        match &self.scripts {
            Some(Ok(s)) => s,
            _ => &[],
        }
    }

    pub fn runs(&self) -> &[ScriptRunRecord] {
        &self.runs
    }

    pub fn form_open(&self) -> bool {
        self.form.is_some()
    }

    /// What the `scripts-error` element shows.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref().or(self.load_error.as_deref())
    }

    /// The run on screen: its id and how many log lines it holds.
    pub fn pane(&self) -> Option<(i64, usize)> {
        self.pane.as_ref().map(|p| (p.id, p.lines.len()))
    }

    fn script(&self, id: i64) -> Option<&Script> {
        self.scripts().iter().find(|s| s.id == id)
    }
}

fn is_text_like(kind: ScriptArgKind) -> bool {
    matches!(kind, ScriptArgKind::Text | ScriptArgKind::Number)
}

impl Main {
    /// The Scripts tab's state.
    pub fn scripts(&self) -> &Scripts {
        &self.scripts
    }

    /// Loads the list, the stored runs and (on a run route) the run, and
    /// points the run pane at the route's run; nothing off the tab.
    pub(crate) fn load_scripts(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(at) = self.library_at().filter(|at| at.tab == "scripts") else {
            // Off the tab: a run's stream is not followed.
            self.scripts.pane = None;
            return;
        };
        let want = at.run;
        // The pane follows the route; leaving a run drops it (and its stream).
        if self.scripts.pane.as_ref().map(|p| p.id) != want {
            self.scripts.pane = None;
            if let Some(id) = want {
                self.open_pane(id, window, cx);
            }
        }
        self.db_call(
            window,
            cx,
            move |store| {
                let scripts = store.list_scripts(None)?;
                let runs = store.list_script_runs(None, None)?;
                let record = want.map(|id| store.get_script_run(id).map_err(|e| e.to_string()));
                Ok((scripts, runs, record))
            },
            move |this, loaded, window, cx| {
                let s = &mut this.scripts;
                match loaded {
                    Ok((scripts, runs, record)) => {
                        s.scripts = Some(Ok(scripts));
                        s.runs = runs;
                        s.load_error = None;
                        if let (Some(record), Some(pane)) = (record, s.pane.as_mut())
                            && Some(pane.id) == want
                        {
                            pane.record = Some(record);
                        }
                    }
                    // A failed read keeps the list already loaded, and says so.
                    Err(e) => {
                        s.load_error = Some(match s.scripts {
                            Some(Ok(_)) => format!("Could not reload scripts: {e}"),
                            _ => format!("Could not load scripts: {e}"),
                        });
                        if s.scripts.is_none() {
                            s.scripts = Some(Err(e));
                        }
                    }
                }
                // A deleted script's armed delete, a form on a vanished
                // script and a stale run form close.
                let ids: Vec<i64> = s.scripts().iter().map(|x| x.id).collect();
                if s.armed.is_some_and(|id| !ids.contains(&id)) {
                    s.armed = None;
                }
                if s.form
                    .as_ref()
                    .and_then(|f| f.editing)
                    .is_some_and(|id| !ids.contains(&id))
                {
                    s.form = None;
                }
                if s.opening.is_some_and(|id| !ids.contains(&id)) {
                    s.opening = None;
                }
                this.sync_run_form(window, cx);
                cx.notify();
            },
        );
    }

    // --- the authoring form ---

    fn arg_row(window: &mut Window, cx: &mut Context<Self>, draft: &ArgDraft) -> ArgRow {
        let input = |window: &mut Window, cx: &mut Context<Self>, v: &str| {
            cx.new(|cx| InputState::new(window, cx).default_value(v.to_string()))
        };
        let name = input(window, cx, &draft.name);
        let label = input(window, cx, &draft.label);
        let default = input(window, cx, &draft.default);
        let choices = input(window, cx, &draft.choices);
        let subs = [&name, &label, &default, &choices]
            .into_iter()
            .map(|e| cx.subscribe(e, |_, _, _: &InputEvent, cx| cx.notify()))
            .collect();
        ArgRow {
            name,
            label,
            default,
            choices,
            kind: draft.kind,
            required: draft.required,
            _subs: subs,
        }
    }

    /// Opens the form: on a new script, or on script `editing`.
    fn open_script_form(
        &mut self,
        editing: Option<i64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let draft = match editing {
            None => script_draft_from(None),
            Some(id) => match self.scripts.script(id) {
                Some(s) => script_draft_from(Some(s)),
                None => return,
            },
        };
        let name = cx.new(|cx| InputState::new(window, cx).default_value(draft.name.clone()));
        let description =
            cx.new(|cx| InputState::new(window, cx).default_value(draft.description.clone()));
        let body = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(6, 18)
                .default_value(draft.body.clone())
        });
        let args = draft
            .args
            .iter()
            .map(|a| Self::arg_row(window, cx, a))
            .collect();
        let subs = vec![
            cx.subscribe(&name, |_, _, _: &InputEvent, cx| cx.notify()),
            cx.subscribe(&description, |_, _, _: &InputEvent, cx| cx.notify()),
            cx.subscribe(&body, |_, _, _: &InputEvent, cx| cx.notify()),
        ];
        self.scripts.form = Some(ScriptForm {
            editing,
            project_id: draft.project_id,
            name,
            description,
            body,
            args,
            error: None,
            saving: false,
            _subs: subs,
        });
        cx.notify();
    }

    fn close_script_form(&mut self, cx: &mut Context<Self>) {
        self.scripts.form = None;
        cx.notify();
    }

    fn add_arg(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let row = Self::arg_row(window, cx, &empty_arg());
        if let Some(f) = self.scripts.form.as_mut() {
            f.args.push(row);
            cx.notify();
        }
    }

    fn script_form_draft(&self, cx: &App) -> Option<ScriptDraft> {
        let f = self.scripts.form.as_ref()?;
        Some(ScriptDraft {
            name: f.name.read(cx).value().to_string(),
            description: f.description.read(cx).value().to_string(),
            project_id: f.project_id.clone(),
            body: f.body.read(cx).value().to_string(),
            args: f
                .args
                .iter()
                .map(|a| ArgDraft {
                    name: a.name.read(cx).value().to_string(),
                    label: a.label.read(cx).value().to_string(),
                    kind: a.kind,
                    required: a.required,
                    default: a.default.read(cx).value().to_string(),
                    choices: a.choices.read(cx).value().to_string(),
                })
                .collect(),
        })
    }

    fn script_form_savable(&self, cx: &App) -> bool {
        let (Some(f), Some(draft)) = (self.scripts.form.as_ref(), self.script_form_draft(cx))
        else {
            return false;
        };
        let current = f.editing.and_then(|id| self.scripts.script(id));
        if f.editing.is_some() && current.is_none() {
            return false;
        }
        is_savable(&draft) && is_dirty(current, &draft)
    }

    /// Creates or updates through `Store`, then reloads; a failure shows under
    /// the form and keeps it open.
    fn save_script(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(draft) = self.script_form_draft(cx) else {
            return;
        };
        if !self.script_form_savable(cx) || self.scripts.form.as_ref().is_some_and(|f| f.saving) {
            return;
        }
        let editing = self.scripts.form.as_ref().and_then(|f| f.editing);
        let p = script_payload(&draft);
        if let Some(f) = self.scripts.form.as_mut() {
            f.saving = true;
            f.error = None;
        }
        cx.notify();
        self.db_call(
            window,
            cx,
            move |store| match editing {
                None => store.create_script(
                    p.project_id,
                    &p.name,
                    p.description.as_deref(),
                    &p.body,
                    &p.args,
                ),
                Some(id) => store.update_script(id, script_patch(p)),
            },
            |this, saved, window, cx| {
                match (saved, this.scripts.form.as_mut()) {
                    (Ok(_), _) => this.scripts.form = None,
                    (Err(e), Some(f)) => {
                        f.saving = false;
                        f.error = Some(e);
                    }
                    (Err(_), None) => {}
                }
                this.load_scripts(window, cx);
                cx.notify();
            },
        );
    }

    fn delete_script(&mut self, id: i64, window: &Window, cx: &mut Context<Self>) {
        self.scripts.armed = None;
        self.db_call(
            window,
            cx,
            move |store| store.delete_script(id),
            move |this, deleted, window, cx| {
                this.scripts.error = deleted.err();
                // A script's runs go with it (the FK cascades).
                if this.scripts.opening == Some(id) {
                    this.scripts.opening = None;
                }
                this.load_scripts(window, cx);
                cx.notify();
            },
        );
    }

    // --- the run form ---

    /// Opens the run form of `script_id` with no run (the list's `run`).
    fn open_run_form(&mut self, script_id: i64, window: &mut Window, cx: &mut Context<Self>) {
        self.scripts.opening = Some(script_id);
        self.scripts.run_form = None;
        self.sync_run_form(window, cx);
        cx.notify();
    }

    /// Back to the list.
    fn close_run(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.scripts.opening = None;
        self.open(route::library_tab_route("scripts"), window, cx);
    }

    /// The script whose run pane is the page: the open run's, else the one
    /// being opened.
    fn run_script_id(&self) -> Option<i64> {
        let at = self.library_at().filter(|at| at.tab == "scripts")?;
        match at.run {
            Some(_) => match self.scripts.pane.as_ref()?.record.as_ref()? {
                Ok(r) => Some(r.script_id),
                Err(_) => None,
            },
            None => self.scripts.opening,
        }
    }

    /// Builds the run form when the page's script changed (keyed on the
    /// script, not the run, so starting a run keeps what was typed). Seeded
    /// from the open run's values, else the defaults.
    fn sync_run_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.run_script_id() else {
            return;
        };
        if self
            .scripts
            .run_form
            .as_ref()
            .is_some_and(|f| f.script_id == id)
        {
            return;
        }
        let Some(script) = self.scripts.script(id).cloned() else {
            return;
        };
        let values = match self.scripts.pane.as_ref().and_then(|p| p.record.as_ref()) {
            Some(Ok(run)) => value_draft_from_run(&script, &run.values),
            _ => value_draft_from(&script),
        };
        let mut inputs = HashMap::new();
        let mut subs = Vec::new();
        let mut picks = BTreeMap::new();
        for arg in &script.args {
            let v = values.get(&arg.name).cloned().unwrap_or_default();
            if is_text_like(arg.kind) {
                let input = cx.new(|cx| InputState::new(window, cx).default_value(v));
                subs.push(cx.subscribe(&input, |_, _, _: &InputEvent, cx| cx.notify()));
                inputs.insert(arg.name.clone(), input);
            } else {
                picks.insert(arg.name.clone(), v);
            }
        }
        self.scripts.run_form = Some(RunForm {
            script_id: id,
            inputs,
            picks,
            error: None,
            unavailable: None,
            starting: false,
            _subs: subs,
        });
    }

    /// The run form as a value draft.
    fn run_form_draft(&self, cx: &App) -> ValueDraft {
        let Some(f) = self.scripts.run_form.as_ref() else {
            return ValueDraft::new();
        };
        let mut draft = f.picks.clone();
        for (name, input) in &f.inputs {
            draft.insert(name.clone(), input.read(cx).value().to_string());
        }
        draft
    }

    fn set_pick(&mut self, name: String, value: String, cx: &mut Context<Self>) {
        if let Some(f) = self.scripts.run_form.as_mut() {
            f.picks.insert(name, value);
            f.error = None;
            cx.notify();
        }
    }

    /// Starts a detached run on serve with the form's values, validated with
    /// `core::scripts::validate_values` first, and opens the run's route.
    fn start_run(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(id) = self.run_script_id() else {
            return;
        };
        let Some(script) = self.scripts.script(id).cloned() else {
            return;
        };
        let running = matches!(
            self.scripts.pane.as_ref().and_then(|p| p.record.as_ref()),
            Some(Ok(r)) if r.status == ScriptRunStatus::Running
        );
        let draft = self.run_form_draft(cx);
        let values = values_for(&script.args, &draft);
        let Some(f) = self.scripts.run_form.as_mut() else {
            return;
        };
        if f.starting || running {
            return;
        }
        f.unavailable = None;
        if let Err(m) = naru::core::scripts::validate_values(&script.args, &values) {
            f.error = Some(format!("validation: {m}"));
            cx.notify();
            return;
        }
        f.error = None;
        f.starting = true;
        cx.notify();
        let body = json!({ "values": values });
        let task = cx.background_spawn(async move {
            let base = crate::serve::base_url();
            crate::guard::check_serve(&base)?;
            let started =
                Serve::new(&base).post(&format!("/api/scripts/{id}/run/detach"), &body)?;
            serde_json::from_value::<ScriptRunRecord>(started).map_err(|e| e.to_string())
        });
        cx.spawn_in(window, async move |this, cx| {
            let done = task.await;
            this.update_in(cx, move |this, window, cx| {
                if let Some(f) = this.scripts.run_form.as_mut()
                    && f.script_id == id
                {
                    f.starting = false;
                    match &done {
                        Ok(_) => f.unavailable = None,
                        Err(e) => f.unavailable = Some(format!("unavailable: {e}")),
                    }
                }
                if let Ok(record) = done {
                    this.scripts.opening = None;
                    this.open(route::library_run_route(record.id), window, cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// `POST /api/script-runs/<id>/stop` on serve.
    fn stop_run(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(pane) = self.scripts.pane.as_mut() else {
            return;
        };
        if pane.stopping {
            return;
        }
        let id = pane.id;
        pane.stopping = true;
        pane.error = None;
        cx.notify();
        let task = cx.background_spawn(async move {
            let base = crate::serve::base_url();
            crate::guard::check_serve(&base)?;
            Serve::new(&base)
                .post(&format!("/api/script-runs/{id}/stop"), &json!({}))
                .map(drop)
        });
        cx.spawn_in(window, async move |this, cx| {
            let done = task.await;
            this.update(cx, move |this, cx| {
                if let Some(p) = this.scripts.pane.as_mut()
                    && p.id == id
                {
                    p.stopping = false;
                    p.error = done.err().map(|e| format!("unavailable: {e}"));
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    // --- the run pane's stream ---

    /// Shows run `id`: a thread follows serve's NDJSON stream (replay, then
    /// live) and sends each event here; dropping the pane stops it at its next
    /// line.
    fn open_pane(&mut self, id: i64, window: &Window, cx: &mut Context<Self>) {
        self.scripts.next_generation += 1;
        let generation = self.scripts.next_generation;
        let stop = Arc::new(AtomicBool::new(false));
        let (tx, mut rx) = mpsc::unbounded::<StreamMsg>();
        let flag = stop.clone();
        std::thread::Builder::new()
            .name("naru-script-stream".into())
            .spawn(move || {
                let base = crate::serve::base_url();
                if let Err(e) = crate::guard::check_serve(&base) {
                    let _ = tx.unbounded_send(StreamMsg::Ended(Err(e)));
                    return;
                }
                let ended = Serve::new(&base).stream_lines(
                    &format!("/api/script-runs/{id}/stream"),
                    || flag.load(Ordering::SeqCst),
                    |line| match parse_event(line) {
                        Some(event) => tx.unbounded_send(StreamMsg::Event(event)).is_ok(),
                        None => true,
                    },
                );
                let _ = tx.unbounded_send(StreamMsg::Ended(ended));
            })
            .ok();
        self.scripts.pane = Some(RunPane {
            id,
            generation,
            record: None,
            lines: Vec::new(),
            unavailable: None,
            stream_error: None,
            stopping: false,
            error: None,
            _cancel: Cancel(stop),
        });
        cx.spawn_in(window, async move |this, cx| {
            while let Some(msg) = rx.next().await {
                let landed = this.update_in(cx, |this, window, cx| {
                    this.stream_msg(id, generation, msg, window, cx)
                });
                if landed.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    fn stream_msg(
        &mut self,
        id: i64,
        generation: u64,
        msg: StreamMsg,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(pane) = self.scripts.pane.as_mut() else {
            return;
        };
        if pane.id != id || pane.generation != generation {
            return;
        }
        let mut reload = false;
        match msg {
            StreamMsg::Event(ScriptRunEvent::Line { stream, t, text }) => {
                pane.lines.push(LogLine { stream, t, text });
            }
            StreamMsg::Event(ScriptRunEvent::Exit { .. }) => reload = true,
            StreamMsg::Event(ScriptRunEvent::Error { message }) => {
                pane.stream_error = Some(message);
                reload = true;
            }
            StreamMsg::Ended(Ok(())) => reload = true,
            StreamMsg::Ended(Err(e)) => {
                pane.unavailable = Some(format!("unavailable: {e}"));
                // A dropped stream must not leave a finished run reading `running`.
                reload = true;
            }
        }
        // The run's final status is the row's: read it again.
        if reload {
            self.load_scripts(window, cx);
        }
        cx.notify();
    }
}

// --- rendering ---------------------------------------------------------------

pub(crate) fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// The Scripts tab body: the list, or a run page.
pub fn render(main: &WeakEntity<Main>, state: &Main, run: Option<i64>, cx: &App) -> AnyElement {
    let s = &state.scripts;
    match run {
        Some(id) => match s.pane.as_ref() {
            Some(pane) => match &pane.record {
                None => muted("Loading…", cx).into_any_element(),
                // The route names a run nothing knows about (pruned, or typed).
                Some(Err(_)) => div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(error_label(
                        "scripts-run-missing",
                        format!("No run {id}."),
                        cx,
                    ))
                    .child(back_button(main, cx))
                    .into_any_element(),
                Some(Ok(record)) => match s.script(record.script_id) {
                    Some(script) => run_page(main, state, script, Some(pane), cx),
                    None => muted("Loading…", cx).into_any_element(),
                },
            },
            None => muted("Loading…", cx).into_any_element(),
        },
        None => match s.opening.and_then(|id| s.script(id)) {
            Some(script) => run_page(main, state, script, None, cx),
            None => list_page(main, state, cx),
        },
    }
}

fn back_button(main: &WeakEntity<Main>, cx: &App) -> gpui::Stateful<gpui::Div> {
    button("scripts-run-back".to_string(), "← scripts", false, true, cx)
        .on_click(act(main, |m, window, cx| m.close_run(window, cx)))
}

/// The list of scripts.
fn list_page(main: &WeakEntity<Main>, state: &Main, cx: &App) -> AnyElement {
    let s = &state.scripts;
    let projects = state.project_list();
    let theme = cx.theme();
    let muted_color = theme.muted_foreground;
    let cyan = theme::palette(cx).cyan;
    let now = now_secs();
    let new_form = s
        .form
        .as_ref()
        .filter(|f| f.editing.is_none())
        .map(|_| form(main, state, cx));
    let list = match &s.scripts {
        None => muted("Loading…", cx).into_any_element(),
        Some(Err(_)) => div().into_any_element(),
        Some(Ok(scripts)) if scripts.is_empty() => label("scripts-empty", "No scripts yet.".into())
            .text_color(muted_color)
            .into_any_element(),
        Some(Ok(scripts)) => div()
            .flex()
            .flex_col()
            .gap_2()
            .children(scripts.iter().map(|script| {
                let id = script.id;
                let base = format!("scripts-item-{id}");
                let editing = s.form.as_ref().and_then(|f| f.editing) == Some(id);
                let where_ = match script.project_id {
                    None => "workspace".to_string(),
                    Some(pid) => projects
                        .iter()
                        .find(|p| p.id == pid)
                        .map_or_else(|| format!("project {pid}"), |p| p.name.clone()),
                };
                let args = if script.args.is_empty() {
                    String::new()
                } else {
                    let names: Vec<&str> = script.args.iter().map(|a| a.name.as_str()).collect();
                    format!(" · {} arg(s): {}", script.args.len(), names.join(", "))
                };
                let runs = runs_for_script(&s.runs, id, RUNS_SHOWN);
                let chips = runs.iter().map(|r| {
                    let rid = r.id;
                    let text = format_run_label(r, now);
                    button(format!("scripts-run-chip-{rid}"), &text, false, true, cx)
                        .on_click(act(main, move |m, window, cx| {
                            m.open(route::library_run_route(rid), window, cx)
                        }))
                });
                let delete: AnyElement = if s.armed == Some(id) {
                    div()
                        .flex()
                        .gap_1()
                        .child(
                            button(
                                format!("{base}-delete-confirm"),
                                "Delete this script? Confirm",
                                false,
                                true,
                                cx,
                            )
                            .text_color(theme.danger)
                            .on_click(act(main, move |m, window, cx| {
                                m.delete_script(id, window, cx)
                            })),
                        )
                        .child(
                            button(format!("{base}-delete-cancel"), "Cancel", false, true, cx)
                                .on_click(act(main, |m, _, cx| {
                                    m.scripts.armed = None;
                                    cx.notify();
                                })),
                        )
                        .into_any_element()
                } else {
                    button(format!("{base}-delete"), "delete", false, true, cx)
                        .on_click(act(main, move |m, _, cx| {
                            m.scripts.armed = Some(id);
                            cx.notify();
                        }))
                        .into_any_element()
                };
                card(group(&base, &script.name), cx)
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .child(
                                label(&format!("{base}-name"), script.name.clone())
                                    .text_color(cyan),
                            )
                            .children(active_run(&s.runs, id).map(|_| {
                                label(&format!("{base}-running"), "● running".into())
                                    .text_color(theme.success)
                            }))
                            .child(
                                label(&format!("{base}-meta"), format!("{where_}{args}"))
                                    .text_size(META)
                                    .text_color(muted_color),
                            ),
                    )
                    .children(
                        script
                            .description
                            .clone()
                            .map(|d| label(&format!("{base}-description"), d)),
                    )
                    .child(
                        label(
                            &format!("{base}-cwd"),
                            format!("runs in {}", cwd_for(script, projects)),
                        )
                        .text_size(META)
                        .text_color(muted_color),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_1()
                            .child(
                                button(format!("{base}-run"), "run", false, true, cx).on_click(
                                    act(main, move |m, window, cx| m.open_run_form(id, window, cx)),
                                ),
                            )
                            .child(
                                button(
                                    format!("{base}-edit"),
                                    if editing { "close" } else { "edit" },
                                    editing,
                                    true,
                                    cx,
                                )
                                .on_click(act(
                                    main,
                                    move |m, window, cx| {
                                        if editing {
                                            m.close_script_form(cx);
                                        } else {
                                            m.open_script_form(Some(id), window, cx);
                                        }
                                    },
                                )),
                            )
                            .child(delete),
                    )
                    .child(div().flex().flex_wrap().gap_1().children(chips))
                    .children(editing.then(|| form(main, state, cx)))
            }))
            .into_any_element(),
    };
    div()
        .flex()
        .flex_col()
        .gap_2()
        .child(heading_h("Scripts", cx))
        .child(div().text_color(muted_color).child(code_text(
            &format!(
                "Shell scripts you author here and run from a generated form. Each declares \
                 its own arguments; a script bound to a project runs in that project's \
                 folder, an unbound one in `{}`.",
                workspace_shown()
            ),
            muted_color,
            cx,
        )))
        .child(
            div().flex().child(
                button("scripts-new".to_string(), "+ new script", false, true, cx)
                    .on_click(act(main, |m, window, cx| {
                        m.open_script_form(None, window, cx)
                    })),
            ),
        )
        .when_some(s.error().map(String::from), |d, e| {
            d.child(error_label("scripts-error", e, cx))
        })
        .children(new_form)
        .child(list)
        .into_any_element()
}

/// The create / edit form of a script.
fn form(main: &WeakEntity<Main>, state: &Main, cx: &App) -> AnyElement {
    let f = state.scripts.form.as_ref().expect("the form is open");
    let theme = cx.theme();
    let muted_color = theme.muted_foreground;
    let draft = state.script_form_draft(cx).expect("the form is open");
    let savable = state.script_form_savable(cx);
    let invalid = script_draft_error(&draft);
    let existing = f.editing.is_some();
    let project_pick = |value: String, text: &str, id: String| {
        let on = f.project_id == value;
        button(id, text, on, true, cx).on_click(act(main, move |m, _, cx| {
            if let Some(f) = m.scripts.form.as_mut() {
                f.project_id = value.clone();
                cx.notify();
            }
        }))
    };
    let projects = std::iter::once(project_pick(
        String::new(),
        "workspace (no project)",
        "scripts-project-none".to_string(),
    ))
    .chain(state.project_list().iter().map(|p| {
        project_pick(
            p.id.to_string(),
            &p.name,
            format!("scripts-project-{}", p.id),
        )
    }));
    let args = f.args.iter().enumerate().map(|(i, row)| {
        let base = format!("scripts-arg-{i}");
        let arg = &draft.args[i];
        let kinds = ARG_KINDS.iter().map(|&k| {
            button(
                format!("{base}-kind-{}", k.as_str()),
                k.as_str(),
                row.kind == k,
                true,
                cx,
            )
            .on_click(act(main, move |m, _, cx| {
                if let Some(r) = m.scripts.form.as_mut().and_then(|f| f.args.get_mut(i)) {
                    r.kind = k;
                    cx.notify();
                }
            }))
        });
        div()
            .flex()
            .flex_col()
            .gap_1()
            .p_1()
            .rounded(theme.radius)
            .border_1()
            .border_color(theme.border)
            .child(line_input(
                &format!("{base}-name"),
                "Argument name",
                &row.name,
            ))
            .child(div().flex().gap_1().children(kinds))
            .child(line_input(
                &format!("{base}-label"),
                "Label (optional)",
                &row.label,
            ))
            .child(line_input(
                &format!("{base}-default"),
                "Default (optional)",
                &row.default,
            ))
            .when(row.kind == ScriptArgKind::Choice, |d| {
                d.child(line_input(
                    &format!("{base}-choices"),
                    "Choices, comma-separated",
                    &row.choices,
                ))
            })
            .child(
                switch(&format!("{base}-required"), "required", row.required, cx).on_click(act(
                    main,
                    move |m, _, cx| {
                        if let Some(r) = m.scripts.form.as_mut().and_then(|f| f.args.get_mut(i)) {
                            r.required = !r.required;
                            cx.notify();
                        }
                    },
                )),
            )
            .child(
                button(format!("{base}-remove"), "remove", false, true, cx).on_click(act(
                    main,
                    move |m, _, cx| {
                        if let Some(f) = m.scripts.form.as_mut()
                            && i < f.args.len()
                        {
                            f.args.remove(i);
                            cx.notify();
                        }
                    },
                )),
            )
            .children(arg_error(arg).map(|e| error_label(&format!("{base}-error"), e, cx)))
    });
    group("scripts-form", "Script form")
        .flex()
        .flex_col()
        .gap_2()
        .p_2()
        .rounded(theme.radius)
        .border_1()
        .border_color(theme.border)
        .child(div().text_lg().child(if existing {
            "Edit script"
        } else {
            "New script"
        }))
        .child(div().text_color(muted_color).child("Name"))
        .child(line_input("scripts-name", "Name", &f.name))
        .child(div().text_color(muted_color).child("Description"))
        .child(line_input(
            "scripts-description",
            "Description",
            &f.description,
        ))
        .child(div().text_color(muted_color).child("Runs in"))
        .child(div().flex().flex_wrap().gap_1().children(projects))
        .child(div().text_color(muted_color).child(
            "Body: shell source, handed to bash -c verbatim. Arguments arrive as \"$1\", \"$2\", \
             … in the order declared below, and as \"$NARU_ARG_NAME\".",
        ))
        .child(textarea("scripts-body", "Body", &f.body))
        .child(div().text_lg().child("Arguments"))
        .children(
            f.args
                .is_empty()
                .then(|| muted("No arguments — the run form will just be a run button.", cx)),
        )
        .children(args)
        .child(
            button("scripts-arg-add".to_string(), "+ argument", false, true, cx)
                .on_click(act(main, |m, window, cx| m.add_arg(window, cx))),
        )
        .child(
            div()
                .flex()
                .gap_1()
                .child(
                    button(
                        "scripts-save".to_string(),
                        if existing { "save" } else { "create" },
                        false,
                        savable && !f.saving,
                        cx,
                    )
                    .on_click(act(main, |m, window, cx| m.save_script(window, cx))),
                )
                .child(
                    button("scripts-cancel".to_string(), "cancel", false, true, cx)
                        .on_click(act(main, |m, _, cx| m.close_script_form(cx))),
                ),
        )
        .when_some(invalid, |d, e| {
            d.child(error_label("scripts-draft-error", e, cx))
        })
        .when_some(f.error.clone(), |d, e| {
            d.child(error_label("scripts-form-error", e, cx))
        })
        .into_any_element()
}

/// A run's page: the generated run form, the run's summary and its log.
fn run_page(
    main: &WeakEntity<Main>,
    state: &Main,
    script: &Script,
    pane: Option<&RunPane>,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let muted_color = theme.muted_foreground;
    let record = pane
        .and_then(|p| p.record.as_ref())
        .and_then(|r| r.as_ref().ok());
    let running = record.is_some_and(|r| r.status == ScriptRunStatus::Running);
    let draft = state.run_form_draft(cx);
    let form_state = state
        .scripts
        .run_form
        .as_ref()
        .filter(|f| f.script_id == script.id);
    let fields = script.args.iter().map(|arg| {
        let base = format!("scripts-run-arg-{}", arg.name);
        let raw = draft.get(&arg.name).map_or("", String::as_str).to_string();
        let title = arg.label.clone().unwrap_or_else(|| arg.name.clone());
        let title = if arg.required {
            format!("{title} *")
        } else {
            title
        };
        let control: AnyElement = match (arg.kind, form_state) {
            (ScriptArgKind::Bool, _) => {
                let name = arg.name.clone();
                let on = raw == "true";
                switch(&base, &title, on, cx)
                    .on_click(act(main, move |m, _, cx| {
                        let v = if on { "false" } else { "true" };
                        m.set_pick(name.clone(), v.to_string(), cx)
                    }))
                    .into_any_element()
            }
            (ScriptArgKind::Choice, _) => {
                let choices = arg.choices.clone().unwrap_or_default();
                group(&base, &title)
                    .flex()
                    .flex_wrap()
                    .gap_1()
                    .children(choices.into_iter().map(|c| {
                        let name = arg.name.clone();
                        let on = raw == c;
                        let value = c.clone();
                        button(format!("{base}-{c}"), &c, on, true, cx).on_click(act(
                            main,
                            move |m, _, cx| {
                                // Choosing the chosen one again is "not supplied".
                                let v = if on { String::new() } else { value.clone() };
                                m.set_pick(name.clone(), v, cx)
                            },
                        ))
                    }))
                    .into_any_element()
            }
            (_, Some(f)) => match f.inputs.get(&arg.name) {
                Some(input) => line_input(&base, &title, input).into_any_element(),
                None => div().into_any_element(),
            },
            _ => div().into_any_element(),
        };
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(div().text_color(muted_color).child(title))
            .child(control)
            .children(value_error(arg, &raw).map(|e| error_label(&format!("{base}-error"), e, cx)))
    });
    let starting = form_state.is_some_and(|f| f.starting);
    let runnable = is_runnable(&script.args, &draft) && !running && !starting;
    let start = button(
        "scripts-run-start".to_string(),
        if running {
            "running…"
        } else if starting {
            "starting…"
        } else {
            "RUN ▶"
        },
        false,
        runnable,
        cx,
    )
    .on_click(act(main, |m, window, cx| m.start_run(window, cx)));
    let now = now_secs();
    let summary = record.map(|r| {
        let state_word = run_state(r);
        let started = parse_stamp(&r.started_at).map_or_else(String::new, format_clock);
        let how = match state_word {
            "running" => "running".to_string(),
            "finished" => format!("exit {}", r.exit_code.unwrap_or_default()),
            other => r.note.clone().unwrap_or_else(|| other.to_string()),
        };
        let took = run_elapsed_ms(r, now).map_or_else(String::new, |ms| {
            format!(
                " · {}",
                if running {
                    format_elapsed(ms)
                } else {
                    format_duration(ms)
                }
            )
        });
        let trunc = if r.truncated {
            " · truncated at 64 KiB"
        } else {
            ""
        };
        (
            state_word,
            format!(
                "{} {started} · {how}{took}{trunc}",
                if running { "started" } else { "last run" }
            ),
            r.cwd
                .clone()
                .unwrap_or_else(|| cwd_for(script, state.project_list())),
            command_line(&script.name, &r.values),
        )
    });
    let log = pane.map(|p| {
        let started = record
            .and_then(|r| parse_stamp(&r.started_at))
            .unwrap_or_default();
        let lines = p.lines.iter().enumerate().map(|(n, l)| {
            let clock = format_clock(started + (l.t / 1000) as i64);
            let tag = if l.stream == ScriptStream::Stderr {
                "stderr "
            } else {
                ""
            };
            tagged(format!("scripts-run-line-{n}"), l.text.clone())
                .role(Role::Label)
                .when(l.stream == ScriptStream::Stderr, |d| {
                    d.text_color(theme.danger)
                })
                .child(format!("{clock} {tag}{}", l.text))
        });
        div()
            .id("scripts-run-log")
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
            .children(lines)
            .when(p.lines.is_empty(), |d| {
                d.child(
                    label(
                        "scripts-run-output-empty",
                        if running {
                            "waiting for output…"
                        } else {
                            "(no output)"
                        }
                        .into(),
                    )
                    .text_color(muted_color),
                )
            })
    });
    group("scripts-run", &script.name)
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(back_button(main, cx))
                .child(label("scripts-run-name", script.name.clone()).text_lg()),
        )
        .children(script.description.clone().map(|d| muted(d, cx)))
        .child(div().flex().flex_col().gap_2().children(fields))
        .when(script.args.is_empty(), |d| {
            d.child(muted("This script takes no arguments.", cx))
        })
        .child(start)
        .when_some(form_state.and_then(|f| f.error.clone()), |d, e| {
            d.child(error_label("scripts-run-error", e, cx))
        })
        .when_some(form_state.and_then(|f| f.unavailable.clone()), |d, e| {
            d.child(error_label("scripts-run-unavailable", e, cx))
        })
        .children(summary.map(|(word, text, cwd, command)| {
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(label("scripts-run-state", word.to_string()))
                .child(label("scripts-run-summary", text))
                .child(label("scripts-run-cwd", format!("cwd {cwd}")).text_color(muted_color))
                .child(label("scripts-run-command", command).text_color(muted_color))
        }))
        .children(pane.map(|p| {
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    button(
                        "scripts-run-stop".to_string(),
                        if p.stopping { "stopping…" } else { "stop" },
                        false,
                        running && !p.stopping,
                        cx,
                    )
                    .on_click(act(main, |m, window, cx| m.stop_run(window, cx))),
                )
                .children(
                    p.unavailable
                        .clone()
                        .map(|e| error_label("scripts-run-unavailable", e, cx)),
                )
                .children(
                    p.stream_error
                        .clone()
                        .map(|e| error_label("scripts-run-stream-error", e, cx)),
                )
                .children(
                    p.error
                        .clone()
                        .map(|e| error_label("scripts-run-stop-error", e, cx)),
                )
        }))
        .children(log)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn arg(name: &str, kind: ScriptArgKind) -> ScriptArg {
        ScriptArg {
            name: name.into(),
            label: None,
            kind,
            required: false,
            default: None,
            choices: None,
        }
    }

    fn draft_arg(name: &str, kind: ScriptArgKind, choices: &str) -> ArgDraft {
        ArgDraft {
            name: name.into(),
            kind,
            choices: choices.into(),
            ..empty_arg()
        }
    }

    fn script(args: Vec<ScriptArg>) -> Script {
        Script {
            id: 1,
            project_id: None,
            name: "release".into(),
            description: Some("ship it".into()),
            body: "echo $1".into(),
            args,
            created_at: "2026-01-01 00:00:00".into(),
            updated_at: "2026-01-01 00:00:00".into(),
        }
    }

    #[test]
    fn choices_are_trimmed_and_blanks_dropped() {
        assert_eq!(parse_choices(" a, b ,, c,"), ["a", "b", "c"]);
        assert!(parse_choices("").is_empty());
    }

    #[test]
    fn an_argument_name_has_a_charset_and_a_length() {
        assert_eq!(arg_name_error(""), Some("an argument needs a name".into()));
        assert!(arg_name_error("_ok-1").is_none());
        assert!(arg_name_error("Version").is_none());
        assert!(
            arg_name_error("1x")
                .unwrap()
                .starts_with("invalid argument name")
        );
        assert!(
            arg_name_error("a b")
                .unwrap()
                .starts_with("invalid argument name")
        );
        assert!(arg_name_error(&"x".repeat(64)).is_none());
        assert_eq!(
            arg_name_error(&"x".repeat(65)),
            Some("an argument name is at most 64 characters".into())
        );
    }

    #[test]
    fn a_choice_needs_choices_and_nothing_else_may_have_them() {
        assert!(arg_error(&draft_arg("c", ScriptArgKind::Choice, "a, b")).is_none());
        assert_eq!(
            arg_error(&draft_arg("c", ScriptArgKind::Choice, " , ")),
            Some("argument \"c\" is a choice and needs a non-empty choices list".into())
        );
        assert_eq!(
            arg_error(&draft_arg("t", ScriptArgKind::Text, "a")),
            Some("argument \"t\" is a text and may not carry choices".into())
        );
        assert!(arg_error(&draft_arg("n", ScriptArgKind::Number, "")).is_none());
    }

    #[test]
    fn argument_names_collide_on_their_env_var() {
        let args = [
            draft_arg("a-b", ScriptArgKind::Text, ""),
            draft_arg("A_B", ScriptArgKind::Text, ""),
        ];
        assert_eq!(
            args_error(&args),
            Some("duplicate argument name \"A_B\": names are unique within a script".into())
        );
        assert!(args_error(&args[..1]).is_none());
    }

    #[test]
    fn a_script_needs_a_name_and_a_body_judged_by_trim() {
        let mut d = script_draft_from(None);
        assert_eq!(script_draft_error(&d), Some("a script needs a name".into()));
        d.name = " x ".into();
        assert_eq!(script_draft_error(&d), Some("a script needs a body".into()));
        d.body = "  \n".into();
        assert_eq!(script_draft_error(&d), Some("a script needs a body".into()));
        d.body = "echo hi\n".into();
        assert!(is_savable(&d));
        d.args.push(draft_arg("", ScriptArgKind::Text, ""));
        assert_eq!(
            script_draft_error(&d),
            Some("an argument needs a name".into())
        );
    }

    #[test]
    fn a_payload_trims_the_name_keeps_the_body_and_nulls_blanks() {
        let d = ScriptDraft {
            name: " rel ".into(),
            description: "  ".into(),
            project_id: "4".into(),
            body: "  echo $1\n".into(),
            args: vec![
                ArgDraft {
                    label: " Version ".into(),
                    default: "1".into(),
                    required: true,
                    ..draft_arg("v", ScriptArgKind::Text, "ignored, not sent")
                },
                draft_arg("env", ScriptArgKind::Choice, "dev, prod"),
            ],
        };
        let p = script_payload(&d);
        assert_eq!(p.name, "rel");
        assert_eq!(p.description, None);
        assert_eq!(p.project_id, Some(4));
        assert_eq!(p.body, "  echo $1\n");
        assert_eq!(p.args[0].label.as_deref(), Some("Version"));
        assert_eq!(p.args[0].default.as_deref(), Some("1"));
        assert_eq!(p.args[0].choices, None);
        assert_eq!(
            p.args[1].choices,
            Some(vec!["dev".to_string(), "prod".to_string()])
        );
        assert_eq!(p.args[1].default, None);
        // And back: a stored script's draft makes the same payload.
        let stored = Script {
            args: p.args.clone(),
            body: p.body.clone(),
            name: p.name.clone(),
            description: None,
            project_id: Some(4),
            ..script(vec![])
        };
        let again = script_draft_from(Some(&stored));
        assert_eq!(script_payload(&again), p);
        assert!(!is_dirty(Some(&stored), &again));
        assert!(is_dirty(
            Some(&stored),
            &ScriptDraft {
                name: "other".into(),
                ..again
            }
        ));
    }

    #[test]
    fn a_new_scripts_dirtiness_is_any_content() {
        assert!(!is_dirty(None, &script_draft_from(None)));
        let mut d = script_draft_from(None);
        d.description = "x".into();
        assert!(is_dirty(None, &d));
        let mut d = script_draft_from(None);
        d.args.push(empty_arg());
        assert!(is_dirty(None, &d));
    }

    #[test]
    fn the_run_form_opens_on_defaults_and_a_bool_starts_false() {
        let mut v = arg("v", ScriptArgKind::Text);
        v.default = Some("1.0".into());
        let s = script(vec![
            v,
            arg("dry", ScriptArgKind::Bool),
            arg("note", ScriptArgKind::Text),
        ]);
        let d = value_draft_from(&s);
        assert_eq!(d["v"], "1.0");
        assert_eq!(d["dry"], "false");
        assert_eq!(d["note"], "");
        // A stored run's values overlay the defaults; a value for an argument
        // since removed is not resurrected.
        let given: BTreeMap<String, String> = [("v", "2.0"), ("gone", "x")]
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        let d = value_draft_from_run(&s, &given);
        assert_eq!(d["v"], "2.0");
        assert!(!d.contains_key("gone"));
        assert_eq!(d["dry"], "false");
    }

    #[test]
    fn a_value_is_judged_as_validate_values_judges_it() {
        let mut req = arg("r", ScriptArgKind::Text);
        req.required = true;
        assert_eq!(value_error(&req, ""), Some("\"r\" is required".into()));
        req.default = Some("d".into());
        assert_eq!(value_error(&req, ""), None);
        let num = arg("n", ScriptArgKind::Number);
        assert_eq!(value_error(&num, ""), None);
        assert_eq!(value_error(&num, " 1e3 "), None);
        assert_eq!(value_error(&num, "inf"), None);
        assert_eq!(
            value_error(&num, "0x10"),
            Some("\"n\" must be a number".into())
        );
        let mut ch = arg("c", ScriptArgKind::Choice);
        ch.choices = Some(vec!["a".into(), "b".into()]);
        assert_eq!(value_error(&ch, "a"), None);
        assert_eq!(
            value_error(&ch, "z"),
            Some("\"c\" must be one of a, b".into())
        );
        assert_eq!(
            value_error(&arg("b", ScriptArgKind::Bool), "whatever"),
            None
        );
        // Agrees with the core validator on the same inputs.
        let s = [req.clone(), num.clone(), ch.clone()];
        for (n, c, ok) in [("1", "a", true), ("x", "a", false), ("1", "q", false)] {
            let values: BTreeMap<String, String> = [("n", n), ("c", c)]
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect();
            let draft: ValueDraft = values.clone();
            assert_eq!(
                naru::core::scripts::validate_values(&s, &values).is_ok(),
                ok
            );
            assert_eq!(is_runnable(&s, &draft), ok);
        }
    }

    #[test]
    fn values_to_send_are_the_filled_declared_boxes() {
        let s = [arg("a", ScriptArgKind::Text), arg("b", ScriptArgKind::Text)];
        let draft: ValueDraft = [("a", "1"), ("b", ""), ("stale", "x")]
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        let values = values_for(&s, &draft);
        assert_eq!(values.len(), 1);
        assert_eq!(values["a"], "1");
    }

    #[test]
    fn store_stamps_parse_as_utc_epoch_seconds() {
        assert_eq!(parse_stamp("1970-01-01 00:00:00"), Some(0));
        assert_eq!(parse_stamp("1970-01-02 00:00:01"), Some(86401));
        assert_eq!(parse_stamp("2026-11-19 18:31:04"), Some(1_795_113_064));
        assert_eq!(parse_stamp("2000-02-29 12:00:00"), Some(951_825_600));
        assert_eq!(parse_stamp("nope"), None);
        assert_eq!(parse_stamp("2026-13-01 00:00:00"), None);
        assert_eq!(parse_stamp("2026-11-19 25:00:00"), None);
        assert_eq!(format_clock(1_795_113_064), "18:31:04");
    }

    #[test]
    fn times_read_as_the_run_pane_words_them() {
        assert_eq!(format_elapsed(0), "00:00");
        assert_eq!(format_elapsed(72_000), "01:12");
        assert_eq!(format_elapsed(3_725_000), "1:02:05");
        assert_eq!(format_elapsed(-5), "00:00");
        assert_eq!(format_duration(800), "0.8s");
        assert_eq!(format_duration(12_300), "12.3s");
        assert_eq!(format_duration(245_000), "4m 05s");
    }

    fn run(
        id: i64,
        status: ScriptRunStatus,
        exit: Option<i32>,
        started: &str,
        ended: Option<&str>,
    ) -> ScriptRunRecord {
        ScriptRunRecord {
            id,
            script_id: 1,
            values: BTreeMap::new(),
            status,
            exit_code: exit,
            note: None,
            truncated: false,
            cwd: None,
            started_at: started.into(),
            ended_at: ended.map(String::from),
        }
    }

    #[test]
    fn a_runs_state_and_label_come_from_its_row() {
        use ScriptRunStatus::*;
        let done = run(
            1,
            Finished,
            Some(0),
            "2026-01-01 14:03:22",
            Some("2026-01-01 14:03:23"),
        );
        assert_eq!(run_state(&done), "finished");
        assert_eq!(format_run_label(&done, 0), "14:03:22 · exit 0 · 1.0s");
        // Finished with no exit code is failed.
        let odd = run(
            2,
            Finished,
            None,
            "2026-01-01 14:03:22",
            Some("2026-01-01 14:03:22"),
        );
        assert_eq!(run_state(&odd), "failed");
        assert_eq!(format_run_label(&odd, 0), "14:03:22 · failed · 0.0s");
        // A live run's clock runs from its own started_at.
        let live = run(3, Running, None, "2026-01-01 14:03:22", None);
        let now = parse_stamp("2026-01-01 14:04:34").unwrap();
        assert_eq!(format_run_label(&live, now), "14:03:22 · running · 01:12");
        assert_eq!(run_elapsed_ms(&live, now), Some(72_000));
        // A clock skewed the other way is zero, and bad stamps still name the run.
        assert_eq!(run_elapsed_ms(&live, 0), Some(0));
        let bad = run(4, Stopped, None, "garbage", None);
        assert_eq!(format_run_label(&bad, 0), "run 4 · stopped");
    }

    #[test]
    fn the_newest_live_run_and_a_scripts_latest_runs() {
        use ScriptRunStatus::*;
        let mut other = run(9, Running, None, "2026-01-01 00:00:00", None);
        other.script_id = 2;
        let runs = [
            run(1, Running, None, "2026-01-01 00:00:00", None),
            run(5, Running, None, "2026-01-01 00:00:00", None),
            run(3, Finished, Some(0), "2026-01-01 00:00:00", None),
            other,
        ];
        assert_eq!(active_run(&runs, 1).map(|r| r.id), Some(5));
        assert_eq!(active_run(&runs, 3).map(|r| r.id), None);
        let ids: Vec<i64> = runs_for_script(&runs, 1, 2).iter().map(|r| r.id).collect();
        assert_eq!(ids, [5, 3]);
        assert!(runs_for_script(&runs, 1, 0).is_empty());
    }

    #[test]
    fn the_command_line_quotes_what_a_shell_would_need_quoted() {
        let values: BTreeMap<String, String> = [("version", "0.30.0"), ("note", "it's ok")]
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        assert_eq!(
            command_line("release", &values),
            "release --set 'note=it'\\''s ok' --set version=0.30.0"
        );
        assert_eq!(command_line("two words", &BTreeMap::new()), "'two words'");
    }

    #[test]
    fn a_stream_line_is_an_event_or_nothing() {
        assert_eq!(
            parse_event(r#"{"type":"line","stream":"stdout","t":12,"text":"hi"}"#),
            Some(ScriptRunEvent::Line {
                stream: ScriptStream::Stdout,
                t: 12,
                text: "hi".into()
            })
        );
        assert!(matches!(
            parse_event(r#"{"type":"exit","code":0,"duration_ms":5,"truncated":false}"#),
            Some(ScriptRunEvent::Exit { code: 0, .. })
        ));
        assert!(parse_event("{not json").is_none());
        assert!(parse_event(r#"{"type":"mystery"}"#).is_none());
    }

    #[test]
    fn where_a_script_runs_is_its_projects_folder_or_the_workspace() {
        let mut s = script(vec![]);
        assert!(cwd_for(&s, &[]).ends_with("workspace"));
        s.project_id = Some(9);
        assert_eq!(cwd_for(&s, &[]), "project 9 (no folder)");
    }
}
