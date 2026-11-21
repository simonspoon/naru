//! The Library screen (task 2911): `library`, `library/scripts`,
//! `library/scripts/runs/<id>` and `library/workflows` (a placeholder until
//! task 2912), the port of `frontend/src/pages/LibraryView.tsx`. This file is
//! the screen's frame (the tab row, `route::library_route`) and the **Claude
//! Code** tab; the Scripts tab is `scripts.rs`.
//!
//! The pure parts are ports of `libraryDraft.ts`, `libraryModel.ts`,
//! `libraryHistory.ts`, `librarySync.ts`, `libraryOverride.ts` (`itemKey`,
//! `foldOverrides`) and `promptPlaceholders.ts`, unit tested below.
//!
//! Reads are `core::library::effective_items(store, None)` (what `GET
//! /api/library` with no project returns), `Store::list_library_versions` and
//! `core::library::sync_status`; every write is the `core` call the API
//! handler makes (`Store::create_library_item`, `library::update_item`,
//! `library::fork_builtin`, `library::set_agent_model`,
//! `Store::delete_library_item`, `library::sync_apply`). As on the other
//! screens, a write reloads the list itself and another process's commit
//! arrives as a `Changes`.
//!
//! The form and the sync pane live in [`Library`], not in the render, so a
//! draft survives a reload and a switch of tab or screen.

use crate::board::describe;
use crate::panels::tagged;
use crate::prefs::{button, code_text, error_label, label, line_input, muted, textarea};
use crate::{Main, route, theme};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, ClickEvent, Context, Div, Entity, InteractiveElement,
    IntoElement, ParentElement, Role, StatefulInteractiveElement, Styled, Subscription, WeakEntity,
    Window, div, px,
};
use gpui_component::ActiveTheme;
use gpui_component::input::{InputEvent, InputState, TextareaState};
use naru::core::library as core_library;
use naru::core::{
    LibraryDiffKind, LibraryDiffLine, LibraryItem, LibraryKind, LibraryPatch, LibraryScope,
    LibrarySyncResult, LibrarySyncRow, LibrarySyncStatus, LibraryVersion, Project,
};
use std::collections::{HashMap, HashSet};

// --- pure: libraryDraft.ts ---------------------------------------------------

/// The seven kinds, in the order the list groups and the form offers them.
pub const KINDS: [LibraryKind; 7] = [
    LibraryKind::Agent,
    LibraryKind::Skill,
    LibraryKind::Hook,
    LibraryKind::Prompt,
    LibraryKind::ClaudeMd,
    LibraryKind::Tool,
    LibraryKind::Panel,
];

pub const SCOPES: [LibraryScope; 2] = [LibraryScope::User, LibraryScope::Project];

/// Longest allowed name (`library_items.name`, half of a filename).
pub const NAME_MAX: usize = 100;

/// Largest allowed body, in UTF-8 bytes.
pub const BODY_MAX_BYTES: usize = 1024 * 1024;

pub fn kind_label(kind: LibraryKind) -> &'static str {
    match kind {
        LibraryKind::Agent => "Agent",
        LibraryKind::Skill => "Skill",
        LibraryKind::Hook => "Hook",
        LibraryKind::Prompt => "Prompt",
        LibraryKind::ClaudeMd => "CLAUDE.md",
        LibraryKind::Tool => "Tool",
        LibraryKind::Panel => "Panel",
    }
}

pub fn scope_label(scope: LibraryScope) -> &'static str {
    match scope {
        LibraryScope::User => "User",
        LibraryScope::Project => "Project",
    }
}

/// The whole form, every field a string so a half-typed value survives
/// (`LibraryDraft`); `project_id` is `""` for no project.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Draft {
    pub kind: LibraryKind,
    pub scope: LibraryScope,
    pub project_id: String,
    pub name: String,
    pub body: String,
    pub export_command: bool,
}

pub fn empty_draft() -> Draft {
    Draft {
        kind: LibraryKind::Agent,
        scope: LibraryScope::User,
        project_id: String::new(),
        name: String::new(),
        body: String::new(),
        export_command: false,
    }
}

pub fn draft_from(item: &LibraryItem) -> Draft {
    Draft {
        kind: item.kind,
        scope: item.scope,
        project_id: item.project_id.map(|p| p.to_string()).unwrap_or_default(),
        name: item.name.clone(),
        body: item.body.clone(),
        export_command: item.export_command,
    }
}

/// Whether the form offers "also a slash command": a prompt's alone.
pub fn offers_export(kind: LibraryKind) -> bool {
    kind == LibraryKind::Prompt
}

/// The `export_command` a save sends: the switch, only where it is offered.
pub fn export_command_for(draft: &Draft) -> bool {
    offers_export(draft.kind) && draft.export_command
}

/// Where an exporting prompt lands on disk (`commandPath`).
pub fn command_path(name: &str) -> String {
    format!(".claude/commands/{}.md", name.trim())
}

/// The error this name would earn from `Store`, or `None`. The charset is the
/// traversal chokepoint: a name never holds `/`, `\` or `..`.
pub fn name_error(name: &str) -> Option<String> {
    if name.is_empty() {
        return Some("a name is required".to_string());
    }
    if name.chars().count() > NAME_MAX {
        return Some(format!("a name is at most {NAME_MAX} characters"));
    }
    if name == "." || name == ".." {
        return Some(format!("\"{name}\" is not a valid name"));
    }
    if name.contains('/') || name.contains('\\') {
        return Some("a name may not contain \"/\" or \"\\\"".to_string());
    }
    let mut chars = name.chars();
    let first_ok = chars.next().is_some_and(|c| c.is_ascii_alphanumeric());
    if !first_ok || !chars.all(|c| c.is_ascii_alphanumeric() || "._-".contains(c)) {
        return Some(format!(
            "invalid name \"{name}\": use ^[A-Za-z0-9][A-Za-z0-9._-]*$"
        ));
    }
    None
}

/// The error this body would earn, measured in UTF-8 bytes.
pub fn body_error(body: &str) -> Option<String> {
    let bytes = body.len();
    (bytes > BODY_MAX_BYTES)
        .then(|| format!("body is at most {BODY_MAX_BYTES} bytes (currently {bytes})"))
}

/// The first error the whole form would earn, or `None` when it can save.
/// Uniqueness of `(kind, scope, project, name)` is a `conflict` only the db
/// can answer.
pub fn draft_error(draft: &Draft) -> Option<String> {
    if let Some(e) = name_error(&draft.name) {
        return Some(e);
    }
    if let Some(e) = body_error(&draft.body) {
        return Some(e);
    }
    if draft.scope == LibraryScope::Project && draft.project_id.is_empty() {
        return Some("a project-scoped item needs a project".to_string());
    }
    if draft.scope == LibraryScope::User && !draft.project_id.is_empty() {
        return Some("a user-scoped item may not bind a project".to_string());
    }
    None
}

pub fn is_savable(draft: &Draft) -> bool {
    draft_error(draft).is_none()
}

/// What a draft creates (`payloadFor`): the name trimmed, the body verbatim.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Payload {
    pub kind: LibraryKind,
    pub scope: LibraryScope,
    pub project_id: Option<i64>,
    pub name: String,
    pub body: String,
    pub export_command: bool,
}

pub fn payload_for(draft: &Draft) -> Payload {
    Payload {
        kind: draft.kind,
        scope: draft.scope,
        project_id: if draft.scope == LibraryScope::Project {
            draft.project_id.parse().ok()
        } else {
            None
        },
        name: draft.name.trim().to_string(),
        body: draft.body.clone(),
        export_command: export_command_for(draft),
    }
}

/// Whether the form differs from what the db last held (`isDirty`). Kind,
/// scope and project cannot change once an item exists, so an existing item
/// compares only name, body and the export flag. (A skill's sibling files are
/// not edited here, so they never differ.)
pub fn is_dirty(item: Option<&LibraryItem>, draft: &Draft) -> bool {
    let p = payload_for(draft);
    match item {
        None => !p.name.is_empty() || !p.body.is_empty() || p.export_command,
        Some(i) => p.name != i.name || p.body != i.body || p.export_command != i.export_command,
    }
}

// --- pure: libraryOverride.ts, libraryModel.ts, promptPlaceholders.ts -------

/// Identifies one row whether it is a stored item or an unshadowed built-in
/// (`itemKey`).
pub fn item_key(item: &LibraryItem) -> String {
    match item.id {
        Some(id) => format!("id:{id}"),
        None => format!("builtin:{}", item.builtin_id.as_deref().unwrap_or("")),
    }
}

/// The row's part of an accessibility id: its id, or `builtin-<builtin id>`.
pub fn slug(item: &LibraryItem) -> String {
    match item.id {
        Some(id) => id.to_string(),
        None => format!("builtin-{}", item.builtin_id.as_deref().unwrap_or("")),
    }
}

/// The list with each built-in a purely user-authored row shadows by name
/// removed, and the keys of the rows that did the shadowing (`foldOverrides`).
/// A fork (`builtin_id` set) is left alone: its built-in is already absent.
/// Matches on `kind scope name`, exactly and case-sensitively, as the db does.
pub fn fold_overrides(items: &[LibraryItem]) -> (Vec<&LibraryItem>, HashSet<String>) {
    let collision = |i: &LibraryItem| (i.kind.as_str(), i.scope.as_str(), i.name.clone());
    let builtins: HashMap<_, _> = items
        .iter()
        .enumerate()
        .filter(|(_, i)| i.builtin)
        .map(|(at, i)| (collision(i), at))
        .collect();
    let mut overriding = HashSet::new();
    let mut shadowed = HashSet::new();
    for item in items {
        if item.builtin || item.builtin_id.is_some() {
            continue;
        }
        if let Some(at) = builtins.get(&collision(item)) {
            overriding.insert(item_key(item));
            shadowed.insert(*at);
        }
    }
    let kept = items
        .iter()
        .enumerate()
        .filter(|(at, _)| !shadowed.contains(at))
        .map(|(_, i)| i)
        .collect();
    (kept, overriding)
}

/// The frontmatter text of `content` when it opens on its first line with
/// `---` and closes with `---` or `...` (`splitFrontmatter`).
fn frontmatter(content: &str) -> Option<&str> {
    let start = content
        .strip_prefix("---\n")
        .or_else(|| content.strip_prefix("---\r\n"))
        .map(|rest| content.len() - rest.len())?;
    let bytes = content.as_bytes();
    let mut at = start;
    while at <= content.len() {
        // A candidate closing marker: `\r?\n` then `---` or `...`.
        let nl = if bytes.get(at) == Some(&b'\n') {
            Some(at + 1)
        } else if bytes.get(at) == Some(&b'\r') && bytes.get(at + 1) == Some(&b'\n') {
            Some(at + 2)
        } else {
            None
        };
        if let Some(after) = nl
            && (content[after..].starts_with("---") || content[after..].starts_with("..."))
        {
            return Some(&content[start..at]);
        }
        at += 1;
        while at < content.len() && !content.is_char_boundary(at) {
            at += 1;
        }
    }
    None
}

/// The `model:` value of an agent body's frontmatter, unquoted, or `None`
/// (`agentModel`).
pub fn agent_model(body: &str) -> Option<String> {
    let front = frontmatter(body)?;
    for line in front.split('\n') {
        let line = line.trim_end_matches('\r');
        let Some(rest) = line.strip_prefix("model") else {
            continue;
        };
        let Some(value) = rest.trim_start().strip_prefix(':') else {
            continue;
        };
        let mut v = value.trim().to_string();
        let quote = v.chars().next().filter(|c| *c == '"' || *c == '\'');
        match quote {
            None => {
                // A trailing ` # comment`.
                if let Some(at) = v.find(" #").or_else(|| v.find("\t#")) {
                    v.truncate(at);
                }
            }
            Some(q) => {
                // The last matching quote followed by nothing but a comment.
                let inner = v
                    .char_indices()
                    .skip(1)
                    .filter(|(_, c)| *c == q)
                    .map(|(at, _)| at)
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .find(|&at| {
                        let rest = v[at + 1..].trim_start();
                        rest.is_empty() || rest.starts_with('#')
                    });
                if let Some(at) = inner {
                    v = v[1..at].to_string();
                }
            }
        }
        let v = v.trim();
        return (!v.is_empty()).then(|| v.to_string());
    }
    None
}

/// The model families the picker offers, first.
pub const MODEL_FAMILIES: [&str; 4] = ["opus", "sonnet", "haiku", "fable"];

/// The picker's choices for an agent body: the four families, then the
/// current value when it is some other string (`modelChoices`).
pub fn model_choices(body: &str) -> Vec<String> {
    let mut list: Vec<String> = MODEL_FAMILIES.iter().map(|m| m.to_string()).collect();
    if let Some(current) = agent_model(body)
        && !list.contains(&current)
    {
        list.push(current);
    }
    list
}

/// The picker's value for a body: the current model, `""` for inherit.
pub fn model_select_value(body: &str) -> String {
    agent_model(body).unwrap_or_default()
}

/// The `model` a picker value is sent as: `""` (inherit) is `None`.
pub fn model_from_select(value: &str) -> Option<String> {
    (!value.is_empty()).then(|| value.to_string())
}

/// What to type into a hook template to splice a library prompt in.
pub fn prompt_placeholder(name: &str) -> String {
    format!("{{prompt:{name}}}")
}

/// Whether a stored fork's built-in changed under it (`builtinReview` is
/// non-null): flagged, stored, and its built-in body known. The review
/// itself is not ported; the row only carries the badge.
pub fn differs_from_builtin(item: &LibraryItem) -> bool {
    item.id.is_some() && item.builtin_updated && item.builtin_body.is_some()
}

// --- pure: libraryHistory.ts -------------------------------------------------

/// One row of the version list and what its detail shows.
#[derive(Clone, Debug, PartialEq)]
pub struct HistoryEntry {
    pub version: LibraryVersion,
    /// The diff of the next-older body against this one; `None` for the oldest.
    pub diff: Option<Vec<LibraryDiffLine>>,
    /// Lines this version added / removed; `None` for the oldest and for an
    /// incomplete diff (one carrying a truncation marker).
    pub added: Option<usize>,
    pub removed: Option<usize>,
    pub source_label: String,
}

/// A line that is neither side's content: how a diff says it stopped.
fn is_marker(line: &LibraryDiffLine) -> bool {
    line.mesa_line.is_none() && line.disk_line.is_none()
}

/// The entries in the order the versions arrived (newest first); the last is
/// the oldest, which has no diff and reads `created`.
pub fn history_entries(versions: &[LibraryVersion]) -> Vec<HistoryEntry> {
    versions
        .iter()
        .enumerate()
        .map(|(i, version)| {
            let oldest = i + 1 == versions.len();
            let diff =
                (!oldest).then(|| core_library::diff_lines(&versions[i + 1].body, &version.body));
            let counts = diff.as_ref().filter(|d| !d.iter().any(is_marker)).map(|d| {
                (
                    d.iter()
                        .filter(|l| l.kind == LibraryDiffKind::DiskOnly)
                        .count(),
                    d.iter()
                        .filter(|l| l.kind == LibraryDiffKind::MesaOnly)
                        .count(),
                )
            });
            HistoryEntry {
                version: version.clone(),
                diff,
                added: counts.map(|(a, _)| a),
                removed: counts.map(|(_, r)| r),
                source_label: if oldest {
                    "created".to_string()
                } else {
                    version.source.clone()
                },
            }
        })
        .collect()
}

/// The gutter mark of a diff line read older-to-newer (`diffMark` with the
/// disk side as the target): `-` only in the older body, `+` only in the
/// newer, blank for context and for the truncation marker.
pub fn diff_mark(line: &LibraryDiffLine) -> &'static str {
    match line.kind {
        LibraryDiffKind::MesaOnly => "-",
        LibraryDiffKind::DiskOnly => "+",
        LibraryDiffKind::Context => " ",
    }
}

// --- pure: librarySync.ts ----------------------------------------------------

/// One row's resolution.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Mesa,
    Disk,
    Skip,
}

impl Choice {
    pub const ALL: [Choice; 3] = [Choice::Mesa, Choice::Disk, Choice::Skip];

    pub fn as_str(self) -> &'static str {
        match self {
            Choice::Mesa => "mesa",
            Choice::Disk => "disk",
            Choice::Skip => "skip",
        }
    }
}

pub fn status_label(status: LibrarySyncStatus) -> &'static str {
    match status {
        LibrarySyncStatus::InSync => "In sync",
        LibrarySyncStatus::MesaNew => "New in mesa",
        LibrarySyncStatus::DiskDeleted => "Deleted on disk",
        LibrarySyncStatus::MesaChanged => "Changed in mesa",
        LibrarySyncStatus::DiskChanged => "Changed on disk",
        LibrarySyncStatus::BothChanged => "Conflict",
        LibrarySyncStatus::DiskNew => "New on disk",
    }
}

/// False only for `in-sync`.
pub fn needs_attention(row: &LibrarySyncRow) -> bool {
    row.status != LibrarySyncStatus::InSync
}

/// The choice a fresh scan pre-selects: the side that changed for a one-sided
/// status; `skip` for a conflict and for adopting an unfamiliar file.
pub fn default_choice(row: &LibrarySyncRow) -> Choice {
    match row.status {
        LibrarySyncStatus::MesaNew | LibrarySyncStatus::MesaChanged => Choice::Mesa,
        LibrarySyncStatus::DiskDeleted | LibrarySyncStatus::DiskChanged => Choice::Disk,
        LibrarySyncStatus::InSync | LibrarySyncStatus::BothChanged | LibrarySyncStatus::DiskNew => {
            Choice::Skip
        }
    }
}

/// Counts by status, for the summary line.
pub fn summarize(rows: &[LibrarySyncRow]) -> HashMap<&'static str, usize> {
    let mut counts = HashMap::new();
    for row in rows {
        *counts.entry(row.status.as_str()).or_insert(0) += 1;
    }
    counts
}

/// The `resolutions` for `sync_apply`: one per row that needs one, `in-sync`
/// rows omitted; a row not in `choices` takes its default.
pub fn resolutions_for(
    rows: &[LibrarySyncRow],
    choices: &HashMap<String, Choice>,
) -> Vec<(String, String)> {
    rows.iter()
        .filter(|r| needs_attention(r))
        .map(|r| {
            let choice = choices
                .get(&r.path)
                .copied()
                .unwrap_or_else(|| default_choice(r));
            (r.path.clone(), choice.as_str().to_string())
        })
        .collect()
}

/// The line to show for an apply result: an error is a failure, `applied`
/// (with its note) a success, and anything else a skip.
pub fn result_label(result: &LibrarySyncResult) -> String {
    if result.applied {
        return match &result.note {
            Some(note) => format!("applied — {note}"),
            None => "applied".to_string(),
        };
    }
    match &result.error {
        Some(e) => format!("failed — {e}"),
        None => "skipped".to_string(),
    }
}

/// A sync row's diff as plain lines with a mark, cut at `max` lines. The diff
/// is mesa-vs-disk: `-` is only in mesa, `+` only on disk.
pub fn diff_text(diff: &[LibraryDiffLine], max: usize) -> Vec<String> {
    let mut out: Vec<String> = diff
        .iter()
        .take(max)
        .map(|l| format!("{} {}", diff_mark(l), l.text))
        .collect();
    if diff.len() > max {
        out.push(format!("… {} more lines", diff.len() - max));
    }
    out
}

// --- state -------------------------------------------------------------------

/// The create or edit form. The inputs hold the text; kind, scope, project
/// and the export flag are buttons, so they live here.
struct ItemForm {
    /// The item's [`item_key`]; `None` for a new item.
    editing: Option<String>,
    kind: LibraryKind,
    scope: LibraryScope,
    project_id: String,
    export_command: bool,
    name: Entity<InputState>,
    body: Entity<TextareaState>,
    /// The last failed write, shown under the form.
    error: Option<String>,
    saving: bool,
    _subs: Vec<Subscription>,
}

/// The History panel under one row.
struct History {
    key: String,
    item_id: i64,
    /// `None` while loading.
    entries: Option<Result<Vec<HistoryEntry>, String>>,
    selected: Option<i64>,
    full: bool,
    restoring: bool,
    error: Option<String>,
}

/// The Sync pane.
struct SyncPane {
    project: Option<i64>,
    /// `None` while scanning. Bumped `seq` drops an older answer.
    rows: Option<Result<Vec<LibrarySyncRow>, String>>,
    choices: HashMap<String, Choice>,
    results: Option<Vec<LibrarySyncResult>>,
    error: Option<String>,
    applying: bool,
    seq: u64,
}

/// What `Main` holds for the Claude Code tab.
#[derive(Default)]
pub struct Library {
    /// `None` until the first load answers.
    items: Option<Result<Vec<LibraryItem>, String>>,
    load_error: Option<String>,
    /// The last failed write outside the form (model, delete).
    error: Option<String>,
    form: Option<ItemForm>,
    /// The row whose delete is armed, by key.
    armed: Option<String>,
    /// The agent row whose model picker is open, by key.
    model_open: Option<String>,
    model_busy: Option<String>,
    history: Option<History>,
    sync: Option<SyncPane>,
    /// Hook registrations and orphan hooks (`library_hooks.rs`).
    pub(crate) hooks: crate::library_hooks::Hooks,
    /// Export and import (`library_bundle.rs`).
    pub(crate) bundle: crate::library_bundle::Bundle,
}

impl Library {
    /// How many rows the list holds (built-ins included); `None` while
    /// loading or after a failed first load.
    pub fn count(&self) -> Option<usize> {
        self.items.as_ref()?.as_ref().ok().map(Vec::len)
    }

    pub fn items(&self) -> &[LibraryItem] {
        match &self.items {
            Some(Ok(items)) => items,
            _ => &[],
        }
    }

    pub fn form_open(&self) -> bool {
        self.form.is_some()
    }

    /// What the `library-error` element shows.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref().or(self.load_error.as_deref())
    }

    /// The sync scan's rows, once it answered.
    pub fn sync_rows(&self) -> Option<&[LibrarySyncRow]> {
        match &self.sync.as_ref()?.rows {
            Some(Ok(rows)) => Some(rows),
            _ => None,
        }
    }

    /// Hook registrations and orphan hooks.
    pub fn hooks(&self) -> &crate::library_hooks::Hooks {
        &self.hooks
    }

    /// Export and import.
    pub fn bundle(&self) -> &crate::library_bundle::Bundle {
        &self.bundle
    }

    pub(crate) fn find(&self, key: &str) -> Option<&LibraryItem> {
        self.items().iter().find(|i| item_key(i) == key)
    }
}

impl Main {
    /// The Claude Code tab's state.
    pub fn library(&self) -> &Library {
        &self.library
    }

    /// The Library position of the open screen, `None` on any other screen.
    pub fn library_at(&self) -> Option<route::LibraryRoute> {
        route::library_route(&self.screen())
    }

    /// Runs `call` on the data thread and hands its answer (`<code>:
    /// <message>` on failure) to `done`, on the main thread.
    pub(crate) fn db_call<T: Send + 'static>(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
        call: impl FnOnce(&mut naru::core::Store) -> naru::core::Result<T> + Send + 'static,
        done: impl FnOnce(&mut Self, Result<T, String>, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let answer = self.data.call(call);
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await.map_err(|e| describe(&e));
            this.update_in(cx, move |this, window, cx| done(this, answer, window, cx))
                .ok();
        })
        .detach();
    }

    /// Loads the list when the Claude Code tab is open; nothing elsewhere.
    pub(crate) fn load_library(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.library_at().is_none_or(|at| at.tab != "claude-code") {
            return;
        }
        self.db_call(
            window,
            cx,
            |store| core_library::effective_items(store, None),
            |this, items, window, cx| {
                let l = &mut this.library;
                // A failed read keeps the list already loaded, and says so.
                match (items, l.items.take()) {
                    (Err(e), Some(Ok(good))) => {
                        l.load_error = Some(format!("Could not reload the library: {e}"));
                        l.items = Some(Ok(good));
                    }
                    (items, _) => {
                        l.load_error = items
                            .as_ref()
                            .err()
                            .map(|e| format!("Could not load the library: {e}"));
                        l.items = Some(items);
                    }
                }
                // An armed delete, an open picker, a history panel or an edit
                // form on a row that is gone (deleted elsewhere) closes.
                let keys: HashSet<String> = l.items().iter().map(item_key).collect();
                if l.armed.as_ref().is_some_and(|k| !keys.contains(k)) {
                    l.armed = None;
                }
                if l.model_open.as_ref().is_some_and(|k| !keys.contains(k)) {
                    l.model_open = None;
                }
                if l.history.as_ref().is_some_and(|h| !keys.contains(&h.key)) {
                    l.history = None;
                }
                if l.form
                    .as_ref()
                    .and_then(|f| f.editing.as_ref())
                    .is_some_and(|k| !keys.contains(k))
                {
                    l.form = None;
                }
                // Each hook row's registration, read against the new list.
                this.load_library_hooks(window, cx);
                cx.notify();
            },
        );
        // An open history reads its versions again.
        if let Some(h) = &self.library.history {
            let (key, id) = (h.key.clone(), h.item_id);
            self.load_versions(key, id, window, cx);
        }
    }

    // --- the form ---

    /// Opens the form: on a new item, or on the row with key `editing`.
    fn open_item_form(
        &mut self,
        editing: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let draft = match &editing {
            None => empty_draft(),
            Some(key) => match self.library.find(key) {
                Some(item) => draft_from(item),
                None => return,
            },
        };
        let name = cx.new(|cx| InputState::new(window, cx).default_value(draft.name.clone()));
        let body = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(6, 18)
                .default_value(draft.body.clone())
        });
        // The draft error is live: every keystroke redraws.
        let subs = vec![
            cx.subscribe(&name, |_, _, _: &InputEvent, cx| cx.notify()),
            cx.subscribe(&body, |_, _, _: &InputEvent, cx| cx.notify()),
        ];
        self.library.form = Some(ItemForm {
            editing,
            kind: draft.kind,
            scope: draft.scope,
            project_id: draft.project_id,
            export_command: draft.export_command,
            name,
            body,
            error: None,
            saving: false,
            _subs: subs,
        });
        cx.notify();
    }

    fn close_item_form(&mut self, cx: &mut Context<Self>) {
        self.library.form = None;
        cx.notify();
    }

    fn item_form_draft(&self, cx: &App) -> Option<Draft> {
        let f = self.library.form.as_ref()?;
        Some(Draft {
            kind: f.kind,
            scope: f.scope,
            project_id: f.project_id.clone(),
            name: f.name.read(cx).value().to_string(),
            body: f.body.read(cx).value().to_string(),
            export_command: f.export_command,
        })
    }

    /// The row the open form edits.
    fn item_form_item(&self) -> Option<&LibraryItem> {
        let key = self.library.form.as_ref()?.editing.as_ref()?;
        self.library.find(key)
    }

    fn item_form_savable(&self, cx: &App) -> bool {
        let (Some(f), Some(draft)) = (self.library.form.as_ref(), self.item_form_draft(cx)) else {
            return false;
        };
        // A form whose row vanished cannot save.
        if f.editing.is_some() && self.item_form_item().is_none() {
            return false;
        }
        is_savable(&draft) && is_dirty(self.item_form_item(), &draft)
    }

    fn set_form(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut ItemForm)) {
        if let Some(form) = self.library.form.as_mut() {
            f(form);
            cx.notify();
        }
    }

    /// Creates, updates or forks through `core`, then reloads. A success
    /// closes the form; a failure shows its error under it and keeps it open.
    fn save_item(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(draft) = self.item_form_draft(cx) else {
            return;
        };
        if !self.item_form_savable(cx) || self.library.form.as_ref().is_some_and(|f| f.saving) {
            return;
        }
        let item = self.item_form_item().cloned();
        let p = payload_for(&draft);
        if let Some(f) = self.library.form.as_mut() {
            f.saving = true;
            f.error = None;
        }
        cx.notify();
        self.db_call(
            window,
            cx,
            move |store| match item {
                None => store.create_library_item(
                    p.kind,
                    p.scope,
                    p.project_id,
                    &p.name,
                    &p.body,
                    None,
                    p.export_command,
                ),
                // An unshadowed built-in: editing forks it.
                Some(item) if item.id.is_none() => core_library::fork_builtin(
                    store,
                    item.builtin_id.as_deref().unwrap_or_default(),
                    &p.body,
                    Some(p.export_command),
                ),
                // A skill's sibling `files` are left untouched (`None`).
                Some(item) => core_library::update_item(
                    store,
                    item.id.unwrap_or_default(),
                    LibraryPatch {
                        name: Some(p.name),
                        body: Some(p.body),
                        export_command: Some(p.export_command),
                        ..Default::default()
                    },
                ),
            },
            |this, saved, window, cx| {
                match (saved, this.library.form.as_mut()) {
                    (Ok(_), _) => this.library.form = None,
                    (Err(e), Some(f)) => {
                        f.saving = false;
                        f.error = Some(e);
                    }
                    (Err(_), None) => {}
                }
                this.load_library(window, cx);
                cx.notify();
            },
        );
    }

    // --- row actions ---

    fn arm_delete(&mut self, key: String, cx: &mut Context<Self>) {
        self.library.armed = Some(key);
        cx.notify();
    }

    fn disarm_delete(&mut self, cx: &mut Context<Self>) {
        self.library.armed = None;
        cx.notify();
    }

    /// Deletes the stored row `id` (a fork's delete restores its built-in).
    fn delete_item(&mut self, id: i64, window: &Window, cx: &mut Context<Self>) {
        self.library.armed = None;
        self.db_call(
            window,
            cx,
            move |store| store.delete_library_item(id),
            |this, deleted, window, cx| {
                this.library.error = deleted.err();
                this.load_library(window, cx);
                cx.notify();
            },
        );
    }

    fn toggle_model_picker(&mut self, key: String, cx: &mut Context<Self>) {
        let open = self.library.model_open.as_ref() == Some(&key);
        self.library.model_open = (!open).then_some(key);
        cx.notify();
    }

    /// Sets an agent's model (`changeModel`): an unshadowed built-in is forked
    /// first, body unchanged, then the model set on the fork.
    fn set_model(
        &mut self,
        key: String,
        model: Option<String>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(item) = self.library.find(&key).cloned() else {
            return;
        };
        if self.library.model_busy.is_some() {
            return;
        }
        self.library.model_busy = Some(key);
        self.library.model_open = None;
        self.library.error = None;
        cx.notify();
        self.db_call(
            window,
            cx,
            move |store| {
                let id = match item.id {
                    Some(id) => id,
                    None => core_library::fork_builtin(
                        store,
                        item.builtin_id.as_deref().unwrap_or_default(),
                        &item.body,
                        Some(item.export_command),
                    )?
                    .id
                    .unwrap_or_default(),
                };
                core_library::set_agent_model(store, id, model.as_deref())
            },
            |this, done, window, cx| {
                this.library.model_busy = None;
                this.library.error = done.err();
                // Reload either way: the fork may have been made.
                this.load_library(window, cx);
                cx.notify();
            },
        );
    }

    // --- history ---

    fn toggle_history(&mut self, key: String, window: &Window, cx: &mut Context<Self>) {
        if self.library.history.as_ref().is_some_and(|h| h.key == key) {
            self.library.history = None;
            cx.notify();
            return;
        }
        let Some(id) = self.library.find(&key).and_then(|i| i.id) else {
            return;
        };
        self.library.history = Some(History {
            key: key.clone(),
            item_id: id,
            entries: None,
            selected: None,
            full: false,
            restoring: false,
            error: None,
        });
        self.load_versions(key, id, window, cx);
        cx.notify();
    }

    fn load_versions(&self, key: String, id: i64, window: &Window, cx: &mut Context<Self>) {
        self.db_call(
            window,
            cx,
            move |store| store.list_library_versions(id),
            move |this, versions, _, cx| {
                if let Some(h) = this.library.history.as_mut()
                    && h.key == key
                {
                    let entries = versions.map(|v| history_entries(&v));
                    // A failed reload keeps the entries already shown.
                    h.entries = match (entries, h.entries.take()) {
                        (Err(_), Some(Ok(good))) => Some(Ok(good)),
                        (entries, _) => Some(entries),
                    };
                }
                cx.notify();
            },
        );
    }

    /// Restores a version: an ordinary body update (`LibraryVersions.restore`).
    fn restore_version(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(h) = self.library.history.as_mut() else {
            return;
        };
        let Some(Ok(entries)) = &h.entries else {
            return;
        };
        let Some(entry) = entries
            .iter()
            .find(|e| Some(e.version.id) == h.selected)
            .or(entries.first())
        else {
            return;
        };
        if h.restoring {
            return;
        }
        let (body, id, key) = (entry.version.body.clone(), h.item_id, h.key.clone());
        h.restoring = true;
        h.error = None;
        cx.notify();
        self.db_call(
            window,
            cx,
            move |store| {
                core_library::update_item(
                    store,
                    id,
                    LibraryPatch {
                        body: Some(body),
                        ..Default::default()
                    },
                )
            },
            move |this, done, window, cx| {
                if let Some(h) = this.library.history.as_mut()
                    && h.key == key
                {
                    h.restoring = false;
                    h.error = done.err();
                }
                this.load_library(window, cx);
                cx.notify();
            },
        );
    }

    // --- sync ---

    fn toggle_sync(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.library.sync.is_some() {
            self.library.sync = None;
            cx.notify();
            return;
        }
        self.library.sync = Some(SyncPane {
            project: None,
            rows: None,
            choices: HashMap::new(),
            results: None,
            error: None,
            applying: false,
            seq: 0,
        });
        self.scan_sync(window, cx);
        cx.notify();
    }

    fn sync_project(&mut self, project: Option<i64>, window: &Window, cx: &mut Context<Self>) {
        if let Some(s) = self.library.sync.as_mut() {
            s.project = project;
            s.choices.clear();
            s.results = None;
            s.error = None;
        }
        self.scan_sync(window, cx);
        cx.notify();
    }

    /// Scans the disk against the library for the pane's project.
    fn scan_sync(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(s) = self.library.sync.as_mut() else {
            return;
        };
        s.seq += 1;
        s.rows = None;
        let (project, seq) = (s.project, s.seq);
        self.db_call(
            window,
            cx,
            move |store| core_library::sync_status(store, project),
            move |this, rows, _, cx| {
                if let Some(s) = this.library.sync.as_mut()
                    && s.seq == seq
                {
                    s.rows = Some(rows);
                }
                cx.notify();
            },
        );
    }

    fn choose_sync(&mut self, path: String, choice: Choice, cx: &mut Context<Self>) {
        if let Some(s) = self.library.sync.as_mut() {
            s.choices.insert(path, choice);
            cx.notify();
        }
    }

    /// Applies every row's choice (`sync_apply`), then scans again and shows
    /// each row's result.
    fn apply_sync(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(s) = self.library.sync.as_mut() else {
            return;
        };
        let Some(Ok(rows)) = &s.rows else {
            return;
        };
        let resolutions = resolutions_for(rows, &s.choices);
        if s.applying || resolutions.is_empty() {
            return;
        }
        let project = s.project;
        s.applying = true;
        s.error = None;
        cx.notify();
        self.db_call(
            window,
            cx,
            move |store| core_library::sync_apply(store, project, &resolutions),
            |this, results, window, cx| {
                if let Some(s) = this.library.sync.as_mut() {
                    s.applying = false;
                    s.choices.clear();
                    match results {
                        Ok(results) => s.results = Some(results),
                        Err(e) => s.error = Some(e),
                    }
                }
                // The apply wrote rows and files: both views read again.
                this.scan_sync(window, cx);
                this.load_library(window, cx);
                cx.notify();
            },
        );
    }
}

// --- rendering ---------------------------------------------------------------

/// A click handler that calls `f` on `Main`.
pub(crate) fn act(
    main: &WeakEntity<Main>,
    f: impl Fn(&mut Main, &mut Window, &mut Context<Main>) + 'static,
) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    let main = main.clone();
    move |_, window, cx| {
        main.update(cx, |m, cx| f(m, window, cx)).ok();
    }
}

/// A group element an accessibility client can find.
pub(crate) fn group(id: &str, aria: &str) -> gpui::Stateful<Div> {
    tagged(id.to_string(), aria.to_string()).role(Role::Group)
}

/// The Library screen, or `None` on any other.
pub fn render(main: &WeakEntity<Main>, state: &Main, cx: &App) -> Option<AnyElement> {
    let at = route::library_route(&state.screen())?;
    let tabs = route::LIBRARY_TABS.iter().map(|&(t, text)| {
        let on = t == at.tab;
        let main = main.clone();
        crate::cc::tab(format!("library-tab-{t}"), text, on, cx).on_click(move |_, window, cx| {
            if !on || at.run.is_some() {
                let to = route::library_tab_route(t);
                main.update(cx, |m, cx| m.open(to, window, cx)).ok();
            }
        })
    });
    let body = match at.tab {
        "claude-code" => items_tab(main, state, cx),
        "scripts" => crate::scripts::render(main, state, at.run, cx),
        _ => crate::workflows::overview(main, state, cx),
    };
    Some(
        group("library", "Library")
            .flex_1()
            .min_h(px(0.))
            .flex()
            .flex_col()
            .gap_2()
            .child(div().flex().flex_wrap().gap_1().children(tabs))
            .child(
                div()
                    .id("library-scroll")
                    .flex_1()
                    .min_h(px(0.))
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(body),
            )
            .into_any_element(),
    )
}

/// The Claude Code tab.
fn items_tab(main: &WeakEntity<Main>, state: &Main, cx: &App) -> AnyElement {
    let l = &state.library;
    let projects = state.project_list();
    let theme = cx.theme();
    let muted_color = theme.muted_foreground;
    let toolbar = div()
        .flex()
        .gap_1()
        .child(
            button("library-new".to_string(), "+ new item", false, true, cx)
                .on_click(act(main, |m, window, cx| {
                    m.open_item_form(None, window, cx)
                })),
        )
        .child(
            button(
                "library-sync".to_string(),
                "sync",
                l.sync.is_some(),
                true,
                cx,
            )
            .on_click(act(main, |m, window, cx| m.toggle_sync(window, cx))),
        )
        .children(crate::library_bundle::buttons(main, state, cx));
    let new_form = l
        .form
        .as_ref()
        .filter(|f| f.editing.is_none())
        .map(|_| form(main, state, cx));
    let list = match &l.items {
        None => muted("Loading…", cx).into_any_element(),
        Some(Err(_)) => div().into_any_element(),
        Some(Ok(items)) if items.is_empty() => {
            label("library-empty", "No library items yet.".into())
                .text_color(muted_color)
                .into_any_element()
        }
        Some(Ok(items)) => {
            let (kept, overriding) = fold_overrides(items);
            let groups = KINDS.iter().filter_map(|&kind| {
                let rows: Vec<AnyElement> = kept
                    .iter()
                    .filter(|i| i.kind == kind)
                    .map(|i| {
                        row(
                            main,
                            state,
                            i,
                            overriding.contains(&item_key(i)),
                            projects,
                            cx,
                        )
                    })
                    .collect();
                (!rows.is_empty()).then(|| {
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(
                            label(
                                &format!("library-group-{}", kind.as_str()),
                                kind_label(kind).to_string(),
                            )
                            .text_size(theme::tokens::TEXT_SM)
                            .text_color(muted_color),
                        )
                        .children(rows)
                })
            });
            div()
                .flex()
                .flex_col()
                .gap(theme::tokens::SPACE_1)
                .children(groups)
                .into_any_element()
        }
    };
    div()
        .flex()
        .flex_col()
        .gap_2()
        .child(div().text_color(muted_color).child(code_text(
            "Agents, skills, hooks, prompts and CLAUDE.md files, stored here and synced \
             against your `.claude` directory file by file. Naru never merges automatically \
             — a sync always shows both sides and asks you to pick. A prompt is reachable \
             from a hook template as `{prompt:<name>}`, and can also be a slash command.",
            muted_color,
            cx,
        )))
        .child(toolbar)
        .when_some(l.error().map(String::from), |d, e| {
            d.child(error_label("library-error", e, cx))
        })
        .children(crate::library_bundle::panes(main, state, cx))
        .children(l.sync.as_ref().map(|s| sync_pane(main, s, projects, cx)))
        .children(new_form)
        .child(list)
        .children(crate::library_hooks::orphans(main, state, cx))
        .into_any_element()
}

/// `.75rem`, the web's `.library-meta` / `.script-meta`.
pub(crate) const META: gpui::Pixels = px(12.);

/// A `.card-list li`: a borderless `--surface` fill, `--r-md`, `.5rem .75rem`
/// padding; hover draws `--border-bright` and a 10px cyan .1 glow.
pub(crate) fn card(el: gpui::Stateful<Div>, cx: &App) -> gpui::Stateful<Div> {
    let p = theme::palette(cx);
    let (bright, glow) = (p.border_bright, p.cyan.opacity(0.1));
    let mut shadow = gpui::BoxShadow::new(px(0.), px(0.), glow);
    shadow.blur_radius = px(10.);
    crate::cc::filled(el, p.surface)
        .px(theme::tokens::SPACE_0_75)
        .py(theme::tokens::SPACE_0_5)
        .hover(move |s| s.border_color(bright).shadow(vec![shadow.clone()]))
}

/// `.library-badge`'s shape: .65rem on a pill, `.05rem .35rem`, a transparent
/// border; the caller colours it.
pub(crate) fn pill<E: Styled>(el: E) -> E {
    el.px(px(5.6))
        .py(px(0.8))
        .rounded(theme::tokens::RADIUS_PILL)
        .border_1()
        .border_color(gpui::transparent_black())
        .text_size(px(10.4))
        .line_height(gpui::relative(1.3))
}

/// An agent's model pill colour (`modelPill`'s family): opus `--violet`,
/// sonnet `--cyan`, haiku `--green`, fable `--magenta`, none `--muted`, any
/// other value the plain badge's `--amber`.
fn model_color(body: &str, p: &theme::Palette) -> gpui::Hsla {
    let Some(model) = agent_model(body) else {
        return p.muted;
    };
    let lower = model.to_lowercase();
    [
        ("opus", p.violet),
        ("sonnet", p.cyan),
        ("haiku", p.green),
        ("fable", p.magenta),
    ]
    .into_iter()
    .find(|(f, _)| lower.contains(f))
    .map_or(p.amber, |(_, c)| c)
}

/// One list row: the head (name, scope, path, badges), the actions and
/// whatever is open under it.
fn row(
    main: &WeakEntity<Main>,
    state: &Main,
    item: &LibraryItem,
    overrides: bool,
    projects: &[Project],
    cx: &App,
) -> AnyElement {
    let l = &state.library;
    let theme = cx.theme();
    let muted_color = theme.muted_foreground;
    let (key, slug) = (item_key(item), slug(item));
    let id = format!("library-item-{slug}");
    let editing = l.form.as_ref().and_then(|f| f.editing.as_ref()) == Some(&key);
    let mut scope = scope_label(item.scope).to_string();
    if item.scope == LibraryScope::Project
        && let Some(pid) = item.project_id
    {
        let name = projects
            .iter()
            .find(|p| p.id == pid)
            .map_or_else(|| format!("project {pid}"), |p| p.name.clone());
        scope.push_str(&format!(" · {name}"));
    }
    let meta = match &item.path {
        Some(path) => format!("{scope} · {path}"),
        None => scope.clone(),
    };
    let mut badges: Vec<(&str, String)> = Vec::new();
    if item.export_command {
        badges.push(("command", "slash command".to_string()));
    }
    if item.builtin {
        badges.push(("builtin", "built-in".to_string()));
    }
    if !item.files.is_empty() {
        badges.push(("files", format!("+{} files", item.files.len())));
    }
    if differs_from_builtin(item) {
        badges.push(("differs", "differs from built-in".to_string()));
    }
    if overrides {
        badges.push(("overrides", "overrides built-in".to_string()));
    }
    let p = theme::palette(cx).clone();
    // `.library-badge`; the one that asks for a decision is `.library-badge-alert`.
    let badges = badges.into_iter().map(|(k, text)| {
        let alert = k == "differs";
        pill(label(&format!("{id}-badge-{k}"), text.clone()))
            .flex_none()
            .bg(p.surface_raised)
            .text_color(if alert { p.red } else { p.amber })
            .when(alert, |d| d.border_color(p.red))
    });
    // `.library-meta`: .75rem on one line; the path (`.library-path`) takes only
    // the room left over and gives way first.
    let meta_el = tagged(format!("{id}-meta"), meta)
        .role(Role::Label)
        .flex_1()
        .min_w(px(0.))
        .flex()
        .gap_1()
        .text_size(META)
        .text_color(muted_color)
        .child(div().flex_none().child(scope))
        .children(item.path.clone().map(|path| {
            div()
                .flex_1()
                .min_w(px(0.))
                .truncate()
                .child(format!("· {path}"))
        }));
    let model = (item.kind == LibraryKind::Agent).then(|| {
        let current = model_select_value(&item.body);
        let shown = if current.is_empty() {
            "inherit".to_string()
        } else {
            current
        };
        let k = key.clone();
        let open = l.model_open.as_ref() == Some(&key);
        let aria = if open {
            format!("model: {shown} (selected)")
        } else {
            format!("model: {shown}")
        };
        // `.library-model-badge`: the badge pill in its family's colour with a
        // currentColor border on no fill, at the row's size
        // (`select.library-model-badge` sets `font: inherit`).
        let color = model_color(&item.body, &p);
        let wash = p.button_hover;
        pill(theme::button(
            tagged(format!("{id}-model"), aria),
            open,
            l.model_busy.is_none(),
            cx,
        ))
        .flex_none()
        .text_size(theme::tokens::TEXT_BODY)
        .font_weight(theme::tokens::WEIGHT_BODY)
        .bg(gpui::transparent_black())
        .text_color(color)
        .border_color(color)
        .when(open, |d| d.bg(wash))
        .child(format!("{shown} ▾"))
        .on_click(act(main, move |m, _, cx| {
            m.toggle_model_picker(k.clone(), cx)
        }))
    });
    let head = div()
        .flex_1()
        .min_w(px(0.))
        .overflow_hidden()
        .flex()
        .items_center()
        .gap(theme::tokens::SPACE_0_5)
        .child(
            label(&format!("{id}-name"), item.name.clone())
                .flex_shrink(1.)
                .min_w(px(0.))
                .truncate()
                .text_color(p.cyan),
        )
        .child(meta_el)
        .when(item.kind == LibraryKind::Prompt, |d| {
            let text = prompt_placeholder(&item.name);
            d.child(
                label(&format!("{id}-placeholder"), text)
                    .flex_none()
                    .font_family(theme::tokens::FONT_MONO)
                    .text_size(META)
                    .text_color(muted_color),
            )
        })
        .children(model)
        .children(badges)
        .children(crate::library_hooks::head(main, state, item, cx));
    // Actions (`.library-actions`): right-aligned on the same line, never cut.
    let mut actions = div()
        .flex_none()
        .flex()
        .items_center()
        .gap(theme::tokens::SPACE_0_5);
    {
        let k = key.clone();
        actions = actions.child(
            button(
                format!("{id}-edit"),
                if editing { "close" } else { "edit" },
                editing,
                true,
                cx,
            )
            .on_click(act(main, move |m, window, cx| {
                if editing {
                    m.close_item_form(cx);
                } else {
                    m.open_item_form(Some(k.clone()), window, cx);
                }
            })),
        );
    }
    actions = actions.children(crate::library_hooks::action(main, state, item, cx));
    if let Some(item_id) = item.id {
        let shown = l.history.as_ref().is_some_and(|h| h.key == key);
        let k = key.clone();
        actions = actions.child(
            button(
                format!("{id}-history"),
                if shown { "hide history" } else { "history" },
                shown,
                true,
                cx,
            )
            .on_click(act(main, move |m, window, cx| {
                m.toggle_history(k.clone(), window, cx)
            })),
        );
        if l.armed.as_ref() == Some(&key) {
            actions = actions
                .child(
                    button(
                        format!("{id}-delete-confirm"),
                        if item.builtin_id.is_some() {
                            "Delete this fork? The built-in reappears. Confirm"
                        } else {
                            "Delete this item? Confirm"
                        },
                        false,
                        true,
                        cx,
                    )
                    .text_color(theme.danger)
                    .on_click(act(main, move |m, window, cx| {
                        m.delete_item(item_id, window, cx)
                    })),
                )
                .child(
                    button(format!("{id}-delete-cancel"), "Cancel", false, true, cx)
                        .on_click(act(main, |m, _, cx| m.disarm_delete(cx))),
                );
        } else {
            let k = key.clone();
            actions = actions.child(
                button(format!("{id}-delete"), "delete", false, true, cx)
                    .on_click(act(main, move |m, _, cx| m.arm_delete(k.clone(), cx))),
            );
        }
    }
    let picker = (l.model_open.as_ref() == Some(&key)).then(|| {
        let current = model_select_value(&item.body);
        let choices = std::iter::once(String::new()).chain(model_choices(&item.body));
        div().flex().flex_wrap().gap_1().children(choices.map(|m| {
            let (slug_m, text) = if m.is_empty() {
                ("inherit".to_string(), "inherit".to_string())
            } else {
                (m.clone(), m.clone())
            };
            let k = key.clone();
            button(
                format!("{id}-model-{slug_m}"),
                &text,
                m == current,
                true,
                cx,
            )
            .on_click(act(main, move |this, window, cx| {
                this.set_model(k.clone(), model_from_select(&m), window, cx)
            }))
        }))
    });
    let history = l
        .history
        .as_ref()
        .filter(|h| h.key == key)
        .map(|h| history_pane(main, h, cx));
    let edit_form = editing.then(|| form(main, state, cx));
    card(group(&id, &item.name), cx)
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(theme::tokens::SPACE_0_75)
                .child(head)
                .child(actions),
        )
        .children(picker)
        .children(history)
        .children(crate::library_hooks::under(main, state, item, cx))
        .children(edit_form)
        .into_any_element()
}

/// The create / edit form.
fn form(main: &WeakEntity<Main>, state: &Main, cx: &App) -> AnyElement {
    let f = state.library.form.as_ref().expect("the form is open");
    let theme = cx.theme();
    let muted_color = theme.muted_foreground;
    let draft = state.item_form_draft(cx).expect("the form is open");
    let savable = state.item_form_savable(cx);
    let invalid = draft_error(&draft);
    let existing = f.editing.is_some();
    let builtin = state.item_form_item().is_some_and(|i| i.id.is_none());
    let kinds = KINDS.iter().map(|&k| {
        button(
            format!("library-kind-{}", k.as_str()),
            kind_label(k),
            f.kind == k,
            !existing,
            cx,
        )
        .on_click(act(main, move |m, _, cx| {
            m.set_form(cx, |f| {
                if f.editing.is_none() {
                    f.kind = k;
                }
            })
        }))
    });
    let scopes = SCOPES.iter().map(|&s| {
        button(
            format!("library-scope-{}", s.as_str()),
            scope_label(s),
            f.scope == s,
            !existing,
            cx,
        )
        .on_click(act(main, move |m, _, cx| {
            m.set_form(cx, |f| {
                if f.editing.is_none() {
                    f.scope = s;
                    if s == LibraryScope::User {
                        f.project_id.clear();
                    }
                }
            })
        }))
    });
    let projects = (f.scope == LibraryScope::Project).then(|| {
        div()
            .flex()
            .flex_wrap()
            .gap_1()
            .children(state.project_list().iter().map(|p| {
                let pid = p.id.to_string();
                let value = pid.clone();
                button(
                    format!("library-project-{}", p.id),
                    &p.name,
                    f.project_id == pid,
                    !existing,
                    cx,
                )
                .on_click(act(main, move |m, _, cx| {
                    let value = value.clone();
                    m.set_form(cx, |f| {
                        if f.editing.is_none() {
                            f.project_id = value;
                        }
                    })
                }))
            }))
    });
    let export = offers_export(f.kind).then(|| {
        crate::prefs::switch(
            "library-export",
            &format!(
                "also a slash command (synced to {})",
                command_path(if draft.name.is_empty() {
                    "<name>"
                } else {
                    &draft.name
                })
            ),
            f.export_command,
            cx,
        )
        .on_click(act(main, |m, _, cx| {
            m.set_form(cx, |f| f.export_command = !f.export_command)
        }))
    });
    let title = match state.item_form_item() {
        None => "New library item".to_string(),
        Some(i) => format!("Edit {}", i.name),
    };
    let save_text = match (existing, builtin) {
        (false, _) => "create",
        (true, true) => "fork",
        (true, false) => "save",
    };
    group("library-form", "Library item form")
        .flex()
        .flex_col()
        .gap_2()
        .p_2()
        .rounded(theme.radius)
        .border_1()
        .border_color(theme.border)
        .child(div().text_lg().child(title))
        .when(builtin, |d| {
            d.child(muted(
                "Editing a built-in forks it into your own copy; Naru never changes it for you.",
                cx,
            ))
        })
        .child(div().flex().flex_wrap().gap_1().children(kinds))
        .child(div().flex().flex_wrap().gap_1().children(scopes))
        .children(projects)
        .child(div().text_color(muted_color).child("Name"))
        .child(if builtin {
            // A fork keeps its built-in's name.
            label("library-name", draft.name.clone()).into_any_element()
        } else {
            line_input("library-name", "Name", &f.name).into_any_element()
        })
        .children(export)
        .child(div().text_color(muted_color).child("Body"))
        .child(textarea("library-body", "Body", &f.body))
        .child(
            div()
                .flex()
                .gap_1()
                .child(
                    button(
                        "library-save".to_string(),
                        save_text,
                        false,
                        savable && !f.saving,
                        cx,
                    )
                    .on_click(act(main, |m, window, cx| m.save_item(window, cx))),
                )
                .child(
                    button("library-cancel".to_string(), "cancel", false, true, cx)
                        .on_click(act(main, |m, _, cx| m.close_item_form(cx))),
                ),
        )
        .when_some(invalid, |d, e| {
            d.child(error_label("library-draft-error", e, cx))
        })
        .when_some(f.error.clone(), |d, e| {
            d.child(error_label("library-form-error", e, cx))
        })
        .into_any_element()
}

/// A monospaced block of plain lines.
pub(crate) fn lines_block(id: &str, lines: Vec<String>, cx: &App) -> AnyElement {
    let theme = cx.theme();
    group(id, &lines.join("\n"))
        .max_h(px(260.))
        .overflow_y_scroll()
        .p_1()
        .rounded(theme.radius)
        .border_1()
        .border_color(theme.border)
        .font_family(theme.mono_font_family.clone())
        .text_sm()
        .flex()
        .flex_col()
        .children(lines.into_iter().map(|l| div().child(l)))
        .into_any_element()
}

/// The History panel under a row.
fn history_pane(main: &WeakEntity<Main>, h: &History, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let panel = group("library-history", "History")
        .flex()
        .flex_col()
        .gap_1()
        .p_2()
        .rounded(theme.radius)
        .border_1()
        .border_color(theme.border);
    let entries = match &h.entries {
        None => return panel.child(muted("Loading…", cx)).into_any_element(),
        Some(Err(e)) => {
            return panel
                .child(error_label("library-history-error", e.clone(), cx))
                .into_any_element();
        }
        Some(Ok(entries)) if entries.is_empty() => {
            return panel.child(muted("No history yet.", cx)).into_any_element();
        }
        Some(Ok(entries)) => entries,
    };
    let current = entries
        .iter()
        .find(|e| Some(e.version.id) == h.selected)
        .unwrap_or(&entries[0]);
    let list = entries.iter().map(|e| {
        let vid = e.version.id;
        let counts = match (e.added, e.removed) {
            (Some(a), Some(r)) => format!(" +{a} -{r}"),
            _ => String::new(),
        };
        button(
            format!("library-version-{vid}"),
            &format!("{} {}{counts}", e.version.created_at, e.source_label),
            e.version.id == current.version.id,
            true,
            cx,
        )
        .on_click(act(main, move |m, _, cx| {
            if let Some(h) = m.library.history.as_mut() {
                h.selected = Some(vid);
                h.error = None;
                cx.notify();
            }
        }))
    });
    let tabs = div()
        .flex()
        .gap_1()
        .child(
            button(
                "library-history-tab-diff".to_string(),
                "diff vs previous",
                !h.full,
                true,
                cx,
            )
            .on_click(act(main, |m, _, cx| {
                if let Some(h) = m.library.history.as_mut() {
                    h.full = false;
                    cx.notify();
                }
            })),
        )
        .child(
            button(
                "library-history-tab-full".to_string(),
                "full text",
                h.full,
                true,
                cx,
            )
            .on_click(act(main, |m, _, cx| {
                if let Some(h) = m.library.history.as_mut() {
                    h.full = true;
                    cx.notify();
                }
            })),
        )
        .child(
            button(
                "library-history-restore".to_string(),
                if h.restoring {
                    "restoring…"
                } else {
                    "restore this version"
                },
                false,
                !h.restoring,
                cx,
            )
            .on_click(act(main, |m, window, cx| m.restore_version(window, cx))),
        );
    let detail = match (&current.diff, h.full) {
        (Some(diff), false) => lines_block(
            "library-history-diff",
            diff.iter()
                .map(|l| format!("{} {}", diff_mark(l), l.text))
                .collect(),
            cx,
        ),
        (None, false) => muted(
            "Initial version — nothing before it, so the whole body follows.",
            cx,
        )
        .into_any_element(),
        (_, true) => lines_block(
            "library-history-body",
            current.version.body.lines().map(String::from).collect(),
            cx,
        ),
    };
    panel
        .child(div().flex().flex_col().gap_1().children(list))
        .child(tabs)
        .when_some(h.error.clone(), |d, e| {
            d.child(error_label("library-history-error", e, cx))
        })
        .child(detail)
        .into_any_element()
}

/// The Sync pane.
fn sync_pane(main: &WeakEntity<Main>, s: &SyncPane, projects: &[Project], cx: &App) -> AnyElement {
    let theme = cx.theme();
    let none = button(
        "library-sync-project-none".to_string(),
        "user-scoped only",
        s.project.is_none(),
        true,
        cx,
    )
    .on_click(act(main, |m, window, cx| m.sync_project(None, window, cx)));
    let picks = projects.iter().map(|p| {
        let pid = p.id;
        button(
            format!("library-sync-project-{pid}"),
            &p.name,
            s.project == Some(pid),
            true,
            cx,
        )
        .on_click(act(main, move |m, window, cx| {
            m.sync_project(Some(pid), window, cx)
        }))
    });
    let body: AnyElement = match &s.rows {
        None => muted("Scanning…", cx).into_any_element(),
        Some(Err(e)) => error_label("library-sync-scan-error", e.clone(), cx).into_any_element(),
        Some(Ok(rows)) => {
            let counts = summarize(rows);
            let in_sync = counts.get("in-sync").copied().unwrap_or(0);
            let attention: Vec<&LibrarySyncRow> =
                rows.iter().filter(|r| needs_attention(r)).collect();
            let summary = if attention.is_empty() {
                format!("Everything is in sync ({in_sync} file(s)).")
            } else {
                format!(
                    "{} file(s) need a decision, {in_sync} already in sync.",
                    attention.len()
                )
            };
            let list = attention.iter().enumerate().map(|(n, r)| {
                let chosen = s
                    .choices
                    .get(&r.path)
                    .copied()
                    .unwrap_or_else(|| default_choice(r));
                let choices = Choice::ALL.iter().map(|&c| {
                    let path = r.path.clone();
                    button(
                        format!("library-sync-{n}-{}", c.as_str()),
                        c.as_str(),
                        chosen == c,
                        true,
                        cx,
                    )
                    .on_click(act(main, move |m, _, cx| {
                        m.choose_sync(path.clone(), c, cx)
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
                    .child(label(
                        &format!("library-sync-row-{n}"),
                        format!("{}: {}", r.path, status_label(r.status)),
                    ))
                    .child(div().flex().gap_1().children(choices))
                    .children(r.diff.as_ref().filter(|d| !d.is_empty()).map(|d| {
                        lines_block(&format!("library-sync-diff-{n}"), diff_text(d, 100), cx)
                    }))
            });
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(label("library-sync-summary", summary))
                .children(list)
                .into_any_element()
        }
    };
    let can_apply =
        matches!(&s.rows, Some(Ok(rows)) if rows.iter().any(needs_attention)) && !s.applying;
    let results = s.results.as_ref().map(|rs| {
        div()
            .flex()
            .flex_col()
            .children(rs.iter().enumerate().map(|(n, r)| {
                let text = format!("{}: {} — {}", r.path, r.choice, result_label(r));
                let l = label(&format!("library-sync-result-{n}"), text);
                if r.error.is_some() {
                    l.text_color(theme.danger)
                } else {
                    l
                }
            }))
    });
    group("library-sync-pane", "Sync library")
        .flex()
        .flex_col()
        .gap_2()
        .p_2()
        .rounded(theme.radius)
        .border_1()
        .border_color(theme.border)
        .child(div().text_lg().child("Sync library"))
        .child(div().flex().flex_wrap().gap_1().child(none).children(picks))
        .child(body)
        .child(
            button(
                "library-sync-apply".to_string(),
                if s.applying { "applying…" } else { "apply" },
                false,
                can_apply,
                cx,
            )
            .on_click(act(main, |m, window, cx| m.apply_sync(window, cx))),
        )
        .when_some(s.error.clone(), |d, e| {
            d.child(error_label("library-sync-error", e, cx))
        })
        .children(results)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(kind: LibraryKind, name: &str, builtin: bool, builtin_id: Option<&str>) -> LibraryItem {
        LibraryItem {
            id: (!builtin).then_some(1),
            name: name.into(),
            kind,
            scope: LibraryScope::User,
            project_id: None,
            body: "body".into(),
            builtin_id: builtin_id.map(String::from),
            builtin,
            export_command: false,
            path: None,
            synced_body: None,
            synced_at: None,
            created_at: None,
            updated_at: None,
            builtin_updated: false,
            builtin_body: None,
            files: Default::default(),
            synced_files: Default::default(),
        }
    }

    fn draft(name: &str) -> Draft {
        Draft {
            name: name.into(),
            ..empty_draft()
        }
    }

    #[test]
    fn a_name_follows_the_stores_charset() {
        assert_eq!(name_error(""), Some("a name is required".into()));
        assert!(name_error("reviewer").is_none());
        assert!(name_error("a.b_c-9").is_none());
        assert!(name_error(&"x".repeat(100)).is_none());
        assert_eq!(
            name_error(&"x".repeat(101)),
            Some("a name is at most 100 characters".into())
        );
        assert_eq!(name_error("."), Some("\".\" is not a valid name".into()));
        assert_eq!(name_error(".."), Some("\"..\" is not a valid name".into()));
        assert_eq!(
            name_error("a/b"),
            Some("a name may not contain \"/\" or \"\\\"".into())
        );
        assert!(name_error("a\\b").unwrap().contains("may not contain"));
        assert!(name_error(".hidden").unwrap().starts_with("invalid name"));
        assert!(name_error("-lead").unwrap().starts_with("invalid name"));
        assert!(name_error("sp ace").unwrap().starts_with("invalid name"));
        assert!(name_error("é").unwrap().starts_with("invalid name"));
    }

    #[test]
    fn a_body_is_bounded_in_utf8_bytes_and_may_be_empty() {
        assert!(body_error("").is_none());
        assert!(body_error(&"x".repeat(BODY_MAX_BYTES)).is_none());
        // 3 bytes each: under the limit in characters, over it in bytes.
        let wide = "€".repeat(BODY_MAX_BYTES / 3 + 1);
        assert!(wide.chars().count() < BODY_MAX_BYTES);
        assert!(body_error(&wide).unwrap().contains("bytes (currently"));
    }

    #[test]
    fn the_scope_and_project_must_agree() {
        let mut d = draft("x");
        assert!(draft_error(&d).is_none() && is_savable(&d));
        d.scope = LibraryScope::Project;
        assert_eq!(
            draft_error(&d),
            Some("a project-scoped item needs a project".into())
        );
        d.project_id = "3".into();
        assert!(draft_error(&d).is_none());
        d.scope = LibraryScope::User;
        assert_eq!(
            draft_error(&d),
            Some("a user-scoped item may not bind a project".into())
        );
        // The name is judged first.
        assert_eq!(draft_error(&draft("")), Some("a name is required".into()));
    }

    #[test]
    fn a_payload_trims_the_name_and_keeps_the_body() {
        let d = Draft {
            kind: LibraryKind::Prompt,
            scope: LibraryScope::Project,
            project_id: "7".into(),
            name: " greet ".into(),
            body: "  hi\n".into(),
            export_command: true,
        };
        let p = payload_for(&d);
        assert_eq!(
            (
                p.name.as_str(),
                p.body.as_str(),
                p.project_id,
                p.export_command
            ),
            ("greet", "  hi\n", Some(7), true)
        );
        // The export flag rides only on a prompt, the project only on project scope.
        let d = Draft {
            kind: LibraryKind::Agent,
            scope: LibraryScope::User,
            project_id: "7".into(),
            ..d
        };
        let p = payload_for(&d);
        assert_eq!((p.project_id, p.export_command), (None, false));
        assert_eq!(command_path(" greet "), ".claude/commands/greet.md");
        assert!(offers_export(LibraryKind::Prompt) && !offers_export(LibraryKind::Skill));
    }

    #[test]
    fn dirty_compares_what_an_edit_can_change() {
        assert!(!is_dirty(None, &empty_draft()));
        assert!(is_dirty(None, &draft("x")));
        let stored = item(LibraryKind::Agent, "a", false, None);
        let same = draft_from(&stored);
        assert!(!is_dirty(Some(&stored), &same));
        assert!(is_dirty(
            Some(&stored),
            &Draft {
                name: "b".into(),
                ..same.clone()
            }
        ));
        assert!(is_dirty(
            Some(&stored),
            &Draft {
                body: "new".into(),
                ..same.clone()
            }
        ));
        // Whitespace around the name is not a change; an export flag on a non-prompt is none.
        assert!(!is_dirty(
            Some(&stored),
            &Draft {
                name: " a ".into(),
                ..same.clone()
            }
        ));
        assert!(!is_dirty(
            Some(&stored),
            &Draft {
                export_command: true,
                ..same
            }
        ));
        let mut prompt = item(LibraryKind::Prompt, "p", false, None);
        let d = draft_from(&prompt);
        prompt.export_command = true;
        assert!(is_dirty(Some(&prompt), &d));
    }

    #[test]
    fn a_built_in_that_a_user_row_shadows_by_name_folds_into_a_badge() {
        let builtin = item(LibraryKind::Agent, "naru-live", true, Some("naru-live"));
        let other = item(LibraryKind::Agent, "other", true, Some("other"));
        let mine = item(LibraryKind::Agent, "naru-live", false, None);
        let all = [builtin.clone(), other.clone(), mine.clone()];
        let (kept, overriding) = fold_overrides(&all);
        assert_eq!(kept.len(), 2);
        assert!(kept.iter().all(|i| !i.builtin || i.name == "other"));
        assert!(overriding.contains(&item_key(&mine)));
        // A fork is left alone, and a different kind or case is no collision.
        let fork = item(LibraryKind::Agent, "naru-live", false, Some("naru-live"));
        let all = [builtin.clone(), fork];
        let (kept, overriding) = fold_overrides(&all);
        assert_eq!((kept.len(), overriding.len()), (2, 0));
        let hook = item(LibraryKind::Hook, "naru-live", false, None);
        let upper = item(LibraryKind::Agent, "Naru-Live", false, None);
        let all = [builtin, hook, upper];
        let (kept, overriding) = fold_overrides(&all);
        assert_eq!((kept.len(), overriding.len()), (3, 0));
        assert_eq!(item_key(&other), "builtin:other");
        assert_eq!(item_key(&mine), "id:1");
        assert_eq!(slug(&other), "builtin-other");
        assert_eq!(slug(&mine), "1");
    }

    #[test]
    fn an_agents_model_is_read_from_its_frontmatter() {
        let m = |b: &str| agent_model(b);
        assert_eq!(
            m("---\nname: a\nmodel: opus\n---\nbody"),
            Some("opus".into())
        );
        assert_eq!(m("---\nmodel : \"sonnet\"\n---\n"), Some("sonnet".into()));
        assert_eq!(m("---\nmodel: 'haiku' # fast\n---\n"), Some("haiku".into()));
        assert_eq!(m("---\nmodel: opus # big\n---\n"), Some("opus".into()));
        assert_eq!(m("---\r\nmodel: opus\r\n---\r\nbody"), Some("opus".into()));
        assert_eq!(
            m("---\nmodel: claude-opus-4[1m]\n...\n"),
            Some("claude-opus-4[1m]".into())
        );
        assert_eq!(m("---\nmodel:\n---\n"), None);
        assert_eq!(m("---\nname: a\n---\nmodel: opus\n"), None);
        assert_eq!(m("no frontmatter\nmodel: opus"), None);
        assert_eq!(m("---\nnot closed\nmodel: opus\n"), None);
        assert_eq!(m("---\nmodelx: opus\n---\n"), None);
        // The choices: the four families, then an unknown current value.
        assert_eq!(model_choices("none"), ["opus", "sonnet", "haiku", "fable"]);
        assert_eq!(
            model_choices("---\nmodel: sonnet\n---\n"),
            ["opus", "sonnet", "haiku", "fable"]
        );
        assert_eq!(
            model_choices("---\nmodel: custom-1\n---\n"),
            ["opus", "sonnet", "haiku", "fable", "custom-1"]
        );
        assert_eq!(model_select_value("none"), "");
        assert_eq!(model_select_value("---\nmodel: opus\n---\n"), "opus");
        assert_eq!(model_from_select(""), None);
        assert_eq!(model_from_select("opus"), Some("opus".into()));
        assert_eq!(prompt_placeholder("greet"), "{prompt:greet}");
    }

    fn version(id: i64, body: &str, source: &str) -> LibraryVersion {
        LibraryVersion {
            id,
            item_id: 1,
            body: body.into(),
            source: source.into(),
            created_at: format!("2026-01-0{id} 00:00:00"),
        }
    }

    #[test]
    fn history_pairs_each_version_with_the_older_one() {
        // Newest first, as the store answers.
        let entries = history_entries(&[
            version(3, "a\nB\nc\nd\n", "edit"),
            version(2, "a\nb\nc\n", "sync-pull"),
            version(1, "a\n", "edit"),
        ]);
        assert_eq!(entries.len(), 3);
        // 3 vs 2: `b` became `B`, `d` added.
        assert_eq!((entries[0].added, entries[0].removed), (Some(2), Some(1)));
        assert_eq!(entries[0].source_label, "edit");
        assert_eq!((entries[1].added, entries[1].removed), (Some(2), Some(0)));
        assert_eq!(entries[1].source_label, "sync-pull");
        // The oldest has no diff and reads `created`.
        assert!(entries[2].diff.is_none());
        assert_eq!((entries[2].added, entries[2].removed), (None, None));
        assert_eq!(entries[2].source_label, "created");
        // The marks read older to newer.
        let marks: String = entries[0]
            .diff
            .as_ref()
            .unwrap()
            .iter()
            .map(diff_mark)
            .collect();
        assert_eq!(marks, " -+ +");
        assert!(history_entries(&[]).is_empty());
    }

    #[test]
    fn a_truncated_diff_reports_no_counts() {
        let big_old: String = (0..2100).map(|i| format!("old{i}\n")).collect();
        let big_new: String = (0..2100).map(|i| format!("new{i}\n")).collect();
        let entries =
            history_entries(&[version(2, &big_new, "edit"), version(1, &big_old, "edit")]);
        assert!(entries[0].diff.as_ref().unwrap().len() > 2000);
        assert_eq!((entries[0].added, entries[0].removed), (None, None));
    }

    fn sync_row(path: &str, status: LibrarySyncStatus) -> LibrarySyncRow {
        LibrarySyncRow {
            item_id: Some(1),
            builtin_id: None,
            name: "n".into(),
            kind: LibraryKind::Agent,
            scope: LibraryScope::User,
            project_id: None,
            path: path.into(),
            status,
            mesa_body: None,
            disk_body: None,
            baseline: None,
            disk_mtime: None,
            mesa_updated_at: None,
            diff: None,
            builtin_updated: false,
            mesa_files: Default::default(),
            disk_files: Default::default(),
        }
    }

    #[test]
    fn sync_defaults_pick_the_side_that_changed_and_never_guess_a_conflict() {
        use LibrarySyncStatus::*;
        let c = |s| default_choice(&sync_row("p", s));
        assert_eq!(c(MesaNew), Choice::Mesa);
        assert_eq!(c(MesaChanged), Choice::Mesa);
        assert_eq!(c(DiskDeleted), Choice::Disk);
        assert_eq!(c(DiskChanged), Choice::Disk);
        assert_eq!(c(BothChanged), Choice::Skip);
        assert_eq!(c(DiskNew), Choice::Skip);
        assert_eq!(c(InSync), Choice::Skip);
        assert!(!needs_attention(&sync_row("p", InSync)));
        assert!(needs_attention(&sync_row("p", BothChanged)));
        assert_eq!(status_label(BothChanged), "Conflict");
        assert_eq!(status_label(DiskNew), "New on disk");
    }

    #[test]
    fn resolutions_omit_in_sync_rows_and_honour_picks() {
        use LibrarySyncStatus::*;
        let rows = [
            sync_row("a", InSync),
            sync_row("b", MesaChanged),
            sync_row("c", BothChanged),
        ];
        let mut picks = HashMap::new();
        picks.insert("c".to_string(), Choice::Disk);
        picks.insert("a".to_string(), Choice::Mesa);
        assert_eq!(
            resolutions_for(&rows, &picks),
            [
                ("b".to_string(), "mesa".to_string()),
                ("c".to_string(), "disk".to_string())
            ]
        );
        let counts = summarize(&rows);
        assert_eq!((counts["in-sync"], counts["mesa-changed"]), (1, 1));
    }

    #[test]
    fn a_skip_reads_skipped_and_only_an_error_is_a_failure() {
        let r = |applied, error: Option<&str>, note: Option<&str>| LibrarySyncResult {
            path: "p".into(),
            choice: "mesa".into(),
            applied,
            error: error.map(String::from),
            note: note.map(String::from),
        };
        assert_eq!(result_label(&r(true, None, None)), "applied");
        assert_eq!(
            result_label(&r(true, None, Some("not on PATH"))),
            "applied — not on PATH"
        );
        assert_eq!(result_label(&r(false, Some("nope"), None)), "failed — nope");
        assert_eq!(result_label(&r(false, None, None)), "skipped");
    }

    #[test]
    fn a_diff_reads_as_marked_plain_lines_cut_at_a_limit() {
        let diff = core_library::diff_lines("a\nb\n", "a\nc\n");
        assert_eq!(diff_text(&diff, 10), ["  a", "- b", "+ c"]);
        assert_eq!(diff_text(&diff, 1), ["  a", "… 2 more lines"]);
    }

    #[test]
    fn a_fork_with_a_changed_built_in_is_flagged_only_when_reviewable() {
        let mut fork = item(LibraryKind::Agent, "a", false, Some("a"));
        assert!(!differs_from_builtin(&fork));
        fork.builtin_updated = true;
        assert!(!differs_from_builtin(&fork));
        fork.builtin_body = Some("new".into());
        assert!(differs_from_builtin(&fork));
        let unshadowed = item(LibraryKind::Agent, "a", true, Some("a"));
        assert!(!differs_from_builtin(&unshadowed));
    }
}
