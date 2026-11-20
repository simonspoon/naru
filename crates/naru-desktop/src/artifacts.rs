//! The project's Artifacts tab (task 2908): `projects/<id>/artifacts`. A
//! list of the project's artifacts (agent-authored pages), the selected one
//! previewed beside it, and the form that creates or edits one.
//!
//! The pure parts are a port of `frontend/src/artifactDraft.ts`: the content
//! types, the draft and its errors, dirtiness and the patch a draft makes.
//!
//! Reads are `Store::list_artifacts(Some(project))` (the call `naru artifact
//! list` makes, bodies included) and `Store::list_tasks(Some(project))` (the
//! task picker); every write is the `Store` method the API handlers call
//! (`create_artifact`, `update_artifact`, `delete_artifact`), none of which
//! has a side effect outside it. As on the board, a write reloads the list
//! itself and another process's commit arrives as a `Changes`.
//!
//! A markdown artifact previews natively. An html or svg one is a document
//! that must run under the render route's CSP (`sandbox allow-scripts`, no
//! same origin): it is shown in a second web view (behind
//! [`whiteboard::Surface`], never created headless) that loads serve's
//! `/api/projects/<id>/artifacts/<id>/render`, and nothing else.

use crate::board::describe;
use crate::panels::tagged;
use crate::whiteboard::{Surface, SurfaceFactory};
use crate::{Main, route};
use crate::{cc, theme};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, InteractiveElement, IntoElement,
    ParentElement, Role, StatefulInteractiveElement, Styled, Subscription, WeakEntity, Window, div,
    px,
};
use gpui_component::ActiveTheme;
use gpui_component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_component::text::TextView;
use naru::core::{Artifact, ArtifactPatch};

/// The route suffix of this tab.
pub const TAB: &str = "artifacts";

/// The allowed `content_type`s (`Store`'s allowlist).
pub const CONTENT_TYPES: [&str; 3] = ["text/html", "image/svg+xml", "text/markdown"];

/// Longest name, in characters of the trimmed name.
pub const NAME_MAX: usize = 200;

/// Largest body, in UTF-8 bytes (`ARTIFACT_BODY_MAX`).
pub const BODY_MAX_BYTES: usize = 2 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenderKind {
    /// html and svg: a sandboxed document in the web view.
    Web,
    /// Rendered natively, never framed.
    Markdown,
}

pub fn render_kind(content_type: &str) -> RenderKind {
    if content_type == "text/markdown" {
        RenderKind::Markdown
    } else {
        RenderKind::Web
    }
}

/// The short id of a content type in an accessibility id, and its label.
fn type_slug(content_type: &str) -> &'static str {
    match content_type {
        "image/svg+xml" => "svg",
        "text/markdown" => "markdown",
        _ => "html",
    }
}

fn type_label(content_type: &str) -> &'static str {
    match content_type {
        "image/svg+xml" => "SVG",
        "text/markdown" => "Markdown",
        _ => "HTML",
    }
}

/// The whole create/edit form, every field a string (`ArtifactDraft`); a
/// `task_id` of `""` is an unbound artifact.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Draft {
    pub name: String,
    pub content_type: String,
    pub task_id: String,
    pub body: String,
}

pub fn empty_draft() -> Draft {
    Draft {
        name: String::new(),
        content_type: "text/html".to_string(),
        task_id: String::new(),
        body: String::new(),
    }
}

pub fn draft_from(artifact: &Artifact) -> Draft {
    Draft {
        name: artifact.name.clone(),
        content_type: artifact.content_type.clone(),
        task_id: artifact.task_id.map(|t| t.to_string()).unwrap_or_default(),
        body: artifact.body.clone(),
    }
}

/// The error this name would earn from `Store`, or `None`. Uniqueness is a
/// `conflict` only the db can answer.
pub fn name_error(name: &str) -> Option<String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Some("a name is required".to_string());
    }
    if trimmed.chars().count() > NAME_MAX {
        return Some(format!("a name is at most {NAME_MAX} characters"));
    }
    None
}

/// The error this body would earn: emptiness is judged by `trim`, the stored
/// value stays verbatim; the size is UTF-8 bytes.
pub fn body_error(body: &str) -> Option<String> {
    if body.trim().is_empty() {
        return Some("a body is required".to_string());
    }
    let bytes = body.len();
    if bytes > BODY_MAX_BYTES {
        return Some(format!(
            "body is at most {BODY_MAX_BYTES} bytes (currently {bytes})"
        ));
    }
    None
}

pub fn content_type_error(content_type: &str) -> Option<String> {
    if CONTENT_TYPES.contains(&content_type) {
        None
    } else {
        Some(format!(
            "invalid content type \"{content_type}\": must be one of {}",
            CONTENT_TYPES.join(", ")
        ))
    }
}

/// The first error the whole form would earn, or `None` when it can save.
pub fn draft_error(draft: &Draft) -> Option<String> {
    name_error(&draft.name)
        .or_else(|| body_error(&draft.body))
        .or_else(|| content_type_error(&draft.content_type))
}

/// What a draft writes: the name trimmed, the body verbatim, `task_id` `""`
/// as `None` (`patchPayload`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Patch {
    pub task_id: Option<i64>,
    pub name: String,
    pub content_type: String,
    pub body: String,
}

pub fn patch(draft: &Draft) -> Patch {
    Patch {
        task_id: if draft.task_id.is_empty() {
            None
        } else {
            draft.task_id.parse().ok()
        },
        name: draft.name.trim().to_string(),
        content_type: draft.content_type.clone(),
        body: draft.body.clone(),
    }
}

/// Whether the form differs from what the db last held (`isDirty`), compared
/// on the patch so whitespace the patch strips never reads as a change. With
/// no artifact (a new one) any content is a change.
pub fn is_dirty(artifact: Option<&Artifact>, draft: &Draft) -> bool {
    let next = patch(draft);
    match artifact {
        None => !next.name.is_empty() || !next.body.is_empty() || next.task_id.is_some(),
        Some(a) => {
            next.name != a.name
                || next.content_type != a.content_type
                || next.body != a.body
                || next.task_id != a.task_id
        }
    }
}

/// The URL the web view loads for artifact `id` of project `project`.
pub fn render_url(base: &str, project: i64, id: i64) -> String {
    format!(
        "{}/api/projects/{project}/artifacts/{id}/render",
        base.trim_end_matches('/')
    )
}

/// Whether the web view is showing: on the Artifacts tab with an html or svg
/// artifact selected, not in the form, and no overlay (a native view covers
/// GPUI popovers) open.
pub fn web_visible(on_tab: bool, web_selected: bool, editing: bool, overlay: bool) -> bool {
    on_tab && web_selected && !editing && !overlay
}

/// Whether the web view may navigate to `url`: `about:blank` / `about:srcdoc`,
/// or an artifact's render route under `base`
/// (`<base>/api/projects/<id>/artifacts/<id>/render`, both ids all digits,
/// no dot segments or escapes; a query or fragment is fine).
pub fn navigation_allowed(base: &str, url: &str) -> bool {
    if url == "about:blank" || url == "about:srcdoc" {
        return true;
    }
    let prefix = format!("{}/api/projects/", base.trim_end_matches('/'));
    let Some(rest) = url.strip_prefix(&prefix) else {
        return false;
    };
    let path = rest.split(['?', '#']).next().unwrap_or_default();
    let parts: Vec<&str> = path.split('/').collect();
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    matches!(parts.as_slice(), [p, "artifacts", a, "render"] if digits(p) && digits(a))
}

/// The artifacts' web view for the app (`main.rs`), confined by
/// [`navigation_allowed`].
pub fn web_factory(base: &str) -> SurfaceFactory {
    crate::whiteboard::confined_factory(base, navigation_allowed)
}

/// The form's fields. The inputs hold the text; the content type and the task
/// are buttons, so they live here as strings.
struct Form {
    /// The artifact being edited; `None` for a new one.
    editing: Option<i64>,
    name: Entity<InputState>,
    body: Entity<TextareaState>,
    content_type: String,
    task_id: String,
    _subs: Vec<Subscription>,
}

/// What `Main` holds for the Artifacts tab.
pub struct Artifacts {
    /// The project the state below belongs to.
    project: Option<i64>,
    /// `None` until the first load answers.
    list: Option<Result<Vec<Artifact>, String>>,
    /// The project's tasks (id, name), for the picker and the row's task.
    tasks: Vec<(i64, String)>,
    selected: Option<i64>,
    form: Option<Form>,
    /// The last write's error.
    error: Option<String>,
    /// The last failed load.
    load_error: Option<String>,
    /// The last web view refusal.
    surface_error: Option<String>,
    /// serve's base URL and the factory of the web view (set by `main.rs`).
    base: Option<String>,
    surface_factory: Option<SurfaceFactory>,
    surface: Option<Box<dyn Surface>>,
    /// What the view last loaded: the URL and the artifact's `updated_at`.
    /// `None` forces the next sync to load again.
    loaded: Option<(String, String)>,
    surface_visible: bool,
    /// A create or save is on its way: a second press waits for it.
    saving: bool,
}

impl Artifacts {
    pub fn new() -> Self {
        Artifacts {
            project: None,
            list: None,
            tasks: Vec::new(),
            selected: None,
            form: None,
            error: None,
            load_error: None,
            surface_error: None,
            base: None,
            surface_factory: None,
            surface: None,
            loaded: None,
            surface_visible: false,
            saving: false,
        }
    }

    fn loaded(&self) -> &[Artifact] {
        match &self.list {
            Some(Ok(list)) => list,
            _ => &[],
        }
    }

    /// How many artifacts the list holds; `None` while loading or after a
    /// failed first load.
    pub fn count(&self) -> Option<usize> {
        self.list.as_ref()?.as_ref().ok().map(Vec::len)
    }

    pub fn selected(&self) -> Option<i64> {
        self.selected
    }

    /// Whether the create/edit form is open.
    pub fn form_open(&self) -> bool {
        self.form.is_some()
    }

    /// What the `artifacts-error` element shows.
    pub fn error(&self) -> Option<&str> {
        self.error
            .as_deref()
            .or(self.load_error.as_deref())
            .or(self.surface_error.as_deref())
    }

    /// Whether the web view is up and showing.
    pub fn web_visible(&self) -> bool {
        self.surface.is_some() && self.surface_visible
    }

    fn selected_artifact(&self) -> Option<&Artifact> {
        let id = self.selected?;
        self.loaded().iter().find(|a| a.id == id)
    }

    /// The name of task `id`, or `task <id>` when the project does not list it.
    fn task_name(&self, id: i64) -> String {
        self.tasks
            .iter()
            .find(|(t, _)| *t == id)
            .map_or_else(|| format!("task {id}"), |(_, n)| n.clone())
    }
}

impl Default for Artifacts {
    fn default() -> Self {
        Self::new()
    }
}

impl Main {
    /// Turns the artifacts' web view on: `factory` makes it on the first
    /// render that needs it (`main.rs` passes `artifacts::web_factory(base)`
    /// with serve's `base`; without one the preview area stays an empty box).
    pub fn set_artifact_surface(&mut self, base: &str, factory: SurfaceFactory) {
        self.artifacts.base = Some(base.trim_end_matches('/').to_string());
        self.artifacts.surface_factory = Some(factory);
    }

    /// The Artifacts tab's state.
    pub fn artifacts(&self) -> &Artifacts {
        &self.artifacts
    }

    /// The project whose Artifacts tab is open, if it is.
    fn artifacts_project(&self) -> Option<i64> {
        let screen = self.screen();
        (route::project_tab(&screen) == Some(TAB))
            .then(|| route::project_id(&screen))
            .flatten()
    }

    /// Points the tab at the open project (dropping what it held when that
    /// changed) and loads its artifacts and tasks; nothing off the tab.
    pub(crate) fn load_artifacts(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(project) = self.artifacts_project() else {
            return;
        };
        if self.artifacts.project != Some(project) {
            let a = &mut self.artifacts;
            a.project = Some(project);
            a.list = None;
            a.tasks.clear();
            a.selected = None;
            a.form = None;
            a.error = None;
            a.load_error = None;
            a.surface_error = None;
            a.loaded = None;
        }
        let list = self
            .data
            .call(move |store| store.list_artifacts(Some(project)));
        let tasks = self.data.call(move |store| store.list_tasks(Some(project)));
        cx.spawn_in(window, async move |this, cx| {
            let list = list.await.map_err(|e| e.to_string());
            let tasks = tasks.await.map_err(|e| e.to_string());
            this.update(cx, |this, cx| {
                if this.artifacts.project == Some(project) {
                    this.artifacts_loaded(list, tasks, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    fn artifacts_loaded(
        &mut self,
        list: Result<Vec<Artifact>, String>,
        tasks: Result<Vec<naru::core::Task>, String>,
        cx: &mut Context<Self>,
    ) {
        let a = &mut self.artifacts;
        // A failed read keeps the list already loaded, and says so.
        match (list, a.list.take()) {
            (Err(e), Some(Ok(good))) => {
                a.load_error = Some(format!("Could not reload artifacts: {e}"));
                a.list = Some(Ok(good));
            }
            (list, _) => {
                a.load_error = list
                    .as_ref()
                    .err()
                    .map(|e| format!("Could not load artifacts: {e}"));
                a.list = Some(list);
            }
        }
        match tasks {
            Ok(tasks) => a.tasks = tasks.into_iter().map(|t| (t.id, t.name)).collect(),
            Err(e) => eprintln!("naru-desktop: artifact task reload failed: {e}"),
        }
        // A selected artifact that is gone (deleted elsewhere) is deselected.
        if let Some(id) = a.selected
            && let Some(Ok(list)) = &a.list
            && !list.iter().any(|x| x.id == id)
        {
            a.selected = None;
            if a.form.as_ref().is_some_and(|f| f.editing == Some(id)) {
                a.form = None;
            }
        }
        cx.notify();
    }

    fn select_artifact(&mut self, id: i64, cx: &mut Context<Self>) {
        self.artifacts.selected = Some(id);
        self.artifacts.form = None;
        self.artifacts.error = None;
        cx.notify();
    }

    /// Opens the form: on a new artifact, or on artifact `editing`.
    fn open_artifact_form(
        &mut self,
        editing: Option<i64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let draft = match editing {
            None => empty_draft(),
            Some(id) => match self.artifacts.loaded().iter().find(|a| a.id == id) {
                Some(a) => draft_from(a),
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
        self.artifacts.form = Some(Form {
            editing,
            name,
            body,
            content_type: draft.content_type,
            task_id: draft.task_id,
            _subs: subs,
        });
        self.artifacts.error = None;
        cx.notify();
    }

    fn close_artifact_form(&mut self, cx: &mut Context<Self>) {
        self.artifacts.form = None;
        self.artifacts.error = None;
        cx.notify();
    }

    fn set_form_type(&mut self, content_type: &str, cx: &mut Context<Self>) {
        if let Some(form) = self.artifacts.form.as_mut() {
            form.content_type = content_type.to_string();
            cx.notify();
        }
    }

    fn set_form_task(&mut self, task_id: String, cx: &mut Context<Self>) {
        if let Some(form) = self.artifacts.form.as_mut() {
            form.task_id = task_id;
            cx.notify();
        }
    }

    /// The form as a draft.
    fn form_draft(&self, cx: &App) -> Option<Draft> {
        let form = self.artifacts.form.as_ref()?;
        Some(Draft {
            name: form.name.read(cx).value().to_string(),
            content_type: form.content_type.clone(),
            task_id: form.task_id.clone(),
            body: form.body.read(cx).value().to_string(),
        })
    }

    /// Whether the form has anything to save, and nothing wrong with it.
    fn form_savable(&self, cx: &App) -> bool {
        let (Some(form), Some(draft)) = (self.artifacts.form.as_ref(), self.form_draft(cx)) else {
            return false;
        };
        let current = form
            .editing
            .and_then(|id| self.artifacts.loaded().iter().find(|a| a.id == id));
        draft_error(&draft).is_none() && is_dirty(current, &draft)
    }

    /// Creates or updates through `Store`, then reloads. A success selects
    /// the saved artifact and closes the form; a failure shows its error and
    /// leaves the form open.
    fn save_artifact(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.artifacts.saving || !self.form_savable(cx) {
            return;
        }
        let (Some(project), Some(draft)) = (self.artifacts.project, self.form_draft(cx)) else {
            return;
        };
        let editing = self.artifacts.form.as_ref().and_then(|f| f.editing);
        let p = patch(&draft);
        let written = self.data.call(move |store| match editing {
            None => {
                store.create_artifact(project, p.task_id, &p.name, Some(&p.content_type), &p.body)
            }
            Some(id) => store.update_artifact(
                id,
                ArtifactPatch {
                    task_id: Some(p.task_id),
                    name: Some(p.name),
                    content_type: Some(p.content_type),
                    body: Some(p.body),
                },
            ),
        });
        self.artifacts.saving = true;
        cx.spawn_in(window, async move |this, cx| {
            let written = written.await;
            this.update_in(cx, |this, window, cx| {
                this.artifacts.saving = false;
                // The person moved to another project meanwhile: its state
                // is not this write's to change.
                if this.artifacts.project != Some(project) {
                    return;
                }
                match written {
                    Ok(saved) => {
                        let a = &mut this.artifacts;
                        a.selected = Some(saved.id);
                        a.form = None;
                        a.error = None;
                        // `updated_at` has one-second resolution: an edit
                        // within the second must still reload the view.
                        a.loaded = None;
                    }
                    Err(e) => this.artifacts.error = Some(describe(&e)),
                }
                // Reload either way: the tab shows what the db holds.
                this.load_artifacts(window, cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Deletes artifact `id` (no confirmation: the contract), then reloads.
    fn delete_artifact(&mut self, id: i64, window: &Window, cx: &mut Context<Self>) {
        let project = self.artifacts.project;
        let written = self.data.call(move |store| store.delete_artifact(id));
        cx.spawn_in(window, async move |this, cx| {
            let written = written.await;
            this.update_in(cx, |this, window, cx| {
                if this.artifacts.project != project {
                    return;
                }
                match written {
                    Ok(_) => {
                        let a = &mut this.artifacts;
                        if a.selected == Some(id) {
                            a.selected = None;
                        }
                        a.error = None;
                    }
                    Err(e) => this.artifacts.error = Some(describe(&e)),
                }
                this.load_artifacts(window, cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Makes the web view when it is first needed, points it at the selected
    /// artifact's render route and shows or hides it (the whiteboard's rule,
    /// `Main::sync_whiteboard`): a native view stays where it was put unless
    /// hidden, so it is hidden the moment the tab is left, the form opens, the
    /// selection is not a web artifact, or an overlay is open. Called from
    /// `Main`'s render, which has the window.
    pub(crate) fn sync_artifacts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let on_tab = self.artifacts_project().is_some();
        let overlay = self.switcher.is_some();
        let a = &self.artifacts;
        let web = a
            .selected_artifact()
            .filter(|x| render_kind(&x.content_type) == RenderKind::Web)
            .map(|x| (x.id, x.updated_at.clone()));
        let want = web_visible(on_tab, web.is_some(), a.form.is_some(), overlay);
        if want
            && self.artifacts.surface.is_none()
            && let Some(factory) = self.artifacts.surface_factory.clone()
        {
            match factory(window, cx) {
                Ok(surface) => self.artifacts.surface = Some(surface),
                Err(why) => {
                    eprintln!("naru-desktop: artifact view: {why}");
                    self.artifacts.surface_error =
                        Some(format!("The artifact view is unavailable: {why}"));
                    self.artifacts.surface_factory = None;
                }
            }
        }
        let a = &mut self.artifacts;
        let key = a
            .project
            .zip(a.base.as_deref())
            .zip(web)
            .map(|((project, base), (id, stamp))| (render_url(base, project, id), stamp));
        let Some(surface) = a.surface.as_mut() else {
            return;
        };
        if want && a.loaded != key {
            // Recorded only once the view took it, so a refusal retries.
            match key.as_ref().map_or(Ok(()), |(u, _)| surface.load(u, cx)) {
                Ok(()) => {
                    a.loaded = key;
                    a.surface_error = None;
                }
                Err(why) => {
                    a.surface_error = Some(format!("The artifact could not load: {why}"));
                }
            }
        }
        if a.surface_visible != want {
            surface.set_visible(want, cx);
            a.surface_visible = want;
        }
    }
}

/// A `0 0 <blur>px <color>` glow.
fn glow(color: gpui::Hsla, blur: f32) -> gpui::BoxShadow {
    let mut s = gpui::BoxShadow::new(px(0.), px(0.), color);
    s.blur_radius = px(blur);
    s
}

/// A small tagged button; `on` marks it (a border and the ` (selected)` label
/// suffix of the cc chips).
fn button(id: String, label: &str, on: bool, cx: &App) -> gpui::Stateful<gpui::Div> {
    let aria = if on {
        format!("{label} (selected)")
    } else {
        label.to_string()
    };
    theme::button(tagged(id, aria), on, true, cx).child(label.to_string())
}

/// The Artifacts tab of the open project, or `None` on any other screen.
pub fn render(main: &WeakEntity<Main>, state: &Main, cx: &App) -> Option<AnyElement> {
    state.artifacts_project()?;
    let a = &state.artifacts;
    let theme = cx.theme();
    let muted = theme.muted_foreground;
    let p = theme::palette(cx).clone();
    let new = main.clone();
    let list = match &a.list {
        None => div().child("Loading…").into_any_element(),
        Some(Err(_)) => div().into_any_element(),
        Some(Ok(items)) if items.is_empty() => {
            tagged("artifacts-empty".to_string(), "No artifacts yet.")
                .role(Role::Label)
                .text_color(muted)
                .child("No artifacts yet.")
                .into_any_element()
        }
        Some(Ok(items)) => {
            let rows = items.iter().map(|item| {
                let id = item.id;
                let on = a.selected == Some(id);
                let meta = match item.task_id {
                    Some(t) => format!("{} · {}", item.content_type, a.task_name(t)),
                    None => item.content_type.clone(),
                };
                let main = main.clone();
                // `.card-list li` (borderless `--surface`, r-md, .5rem .75rem;
                // hover `--border-bright` + a 10px cyan .1 glow), and
                // `.artifacts-list li.selected` (`--cyan` edge, 10px `--cyan-dim`).
                let (hover_edge, hover_glow) = (p.border_bright, glow(p.cyan.opacity(0.1), 10.));
                tagged(format!("artifact-item-{id}"), item.name.clone())
                    .flex_none()
                    .px(theme::tokens::SPACE_0_75)
                    .py(theme::tokens::SPACE_0_5)
                    .flex()
                    .flex_col()
                    .rounded(theme::tokens::RADIUS_MD)
                    // Opaque (`--surface` over `--bg`): GPUI paints a shadow under
                    // the fill, so a translucent card would fill with its glow.
                    .bg(p.bg.blend(p.surface))
                    .border_1()
                    .border_color(if on {
                        p.cyan
                    } else {
                        gpui::transparent_black()
                    })
                    .when(on, |d| d.shadow(vec![glow(p.cyan_dim, 10.)]))
                    .when(!on, |d| {
                        d.hover(move |s| s.border_color(hover_edge).shadow(vec![hover_glow]))
                    })
                    .on_click(move |_, _, cx| {
                        main.update(cx, |m, cx| m.select_artifact(id, cx)).ok();
                    })
                    .child(
                        div()
                            .text_size(theme::tokens::TEXT_SM)
                            .text_color(p.text_h)
                            .child(item.name.clone()),
                    )
                    .child(
                        div()
                            .mt(px(3.2))
                            .text_size(theme::tokens::TEXT_XS)
                            .text_color(muted)
                            .truncate()
                            .child(meta),
                    )
            });
            div()
                .id("artifacts-list")
                .flex_1()
                .min_h(px(0.))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap(theme::tokens::SPACE_0_5)
                .children(rows)
                .into_any_element()
        }
    };
    let left = div()
        .w(px(304.))
        .flex_none()
        .flex()
        .flex_col()
        .gap_2()
        .child(
            button("artifacts-new".to_string(), "+ New artifact", false, cx).on_click(
                move |_, window, cx| {
                    new.update(cx, |m, cx| m.open_artifact_form(None, window, cx))
                        .ok();
                },
            ),
        )
        .child(list);
    let right = if a.form.is_some() {
        form(main, state, cx)
    } else if let Some(item) = a.selected_artifact() {
        detail(main, state, item, cx)
    } else {
        div()
            .text_color(muted)
            .child("Select an artifact, or create one.")
            .into_any_element()
    };
    Some(
        tagged("artifacts".to_string(), "Artifacts")
            .role(Role::Group)
            .flex_1()
            .min_h(px(0.))
            .flex()
            .flex_col()
            .gap_2()
            .when_some(a.error().map(String::from), |d, error| {
                d.child(
                    tagged("artifacts-error".to_string(), error.clone())
                        .role(Role::Label)
                        .text_color(theme.danger)
                        .child(error),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_h(px(0.))
                    .flex()
                    .gap(theme::tokens::SPACE_1)
                    .child(left)
                    .child(
                        // `.artifacts-detail-pane`: a full-height borderless
                        // `--surface` card, r-md, .5rem .75rem. Opaque
                        // (`--surface` over `--bg`): the translucent window
                        // would show what is behind it under the web view's edge.
                        cc::filled(div(), p.bg.blend(p.surface))
                            .flex_1()
                            .min_w(px(0.))
                            .flex()
                            .flex_col()
                            .gap_2()
                            .px(theme::tokens::SPACE_0_75)
                            .py(theme::tokens::SPACE_0_5)
                            .child(right),
                    ),
            )
            .into_any_element(),
    )
}

/// The selected artifact: name, Edit and Delete, and the preview.
fn detail(main: &WeakEntity<Main>, state: &Main, item: &Artifact, cx: &App) -> AnyElement {
    let a = &state.artifacts;
    let theme = cx.theme();
    let (border, id) = (theme.border, item.id);
    let (edit, delete) = (main.clone(), main.clone());
    let preview = match render_kind(&item.content_type) {
        RenderKind::Markdown => tagged("artifact-markdown".to_string(), item.name.clone())
            .role(Role::Group)
            .id("artifact-markdown-scroll")
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scroll()
            .child(
                TextView::markdown(("artifact-markdown-body", id as u64), item.body.clone())
                    .selectable(true),
            )
            .into_any_element(),
        RenderKind::Web => {
            let url = a
                .project
                .zip(a.base.as_deref())
                .map(|(project, base)| render_url(base, project, id))
                .unwrap_or_default();
            tagged("artifact-web".to_string(), url)
                .role(Role::Group)
                .flex_1()
                .min_h(px(200.))
                .rounded(theme.radius)
                .border_1()
                .border_color(border)
                .children(a.surface.as_ref().and_then(|s| s.element()))
                .into_any_element()
        }
    };
    div()
        .flex_1()
        .min_h(px(0.))
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    tagged("artifact-detail-name".to_string(), item.name.clone())
                        .role(Role::Label)
                        .text_size(theme::tokens::TEXT_H2)
                        .font_weight(theme::tokens::WEIGHT_HEADING)
                        .text_color(theme::palette(cx).text_h)
                        .child(item.name.clone()),
                )
                .child(
                    div()
                        .flex()
                        .gap_1()
                        .child(
                            button("artifact-edit".to_string(), "Edit", false, cx).on_click(
                                move |_, window, cx| {
                                    edit.update(cx, |m, cx| {
                                        m.open_artifact_form(Some(id), window, cx)
                                    })
                                    .ok();
                                },
                            ),
                        )
                        .child(
                            crate::workflows::danger("artifact-delete".to_string(), "Delete", cx)
                                .on_click(move |_, window, cx| {
                                    delete
                                        .update(cx, |m, cx| m.delete_artifact(id, window, cx))
                                        .ok();
                                }),
                        ),
                ),
        )
        .child(preview)
        .into_any_element()
}

/// The create/edit form.
fn form(main: &WeakEntity<Main>, state: &Main, cx: &App) -> AnyElement {
    let a = &state.artifacts;
    let form = a.form.as_ref().expect("the form is open");
    let theme = cx.theme();
    let muted = theme.muted_foreground;
    let draft = state.form_draft(cx).expect("the form is open");
    let savable = state.form_savable(cx);
    let invalid = draft_error(&draft);
    let types = CONTENT_TYPES.iter().map(|&ct| {
        let main = main.clone();
        button(
            format!("artifact-type-{}", type_slug(ct)),
            type_label(ct),
            form.content_type == ct,
            cx,
        )
        .on_click(move |_, _, cx| {
            main.update(cx, |m, cx| m.set_form_type(ct, cx)).ok();
        })
    });
    let tasks = std::iter::once((String::new(), "(none)".to_string()))
        .chain(
            a.tasks
                .iter()
                .map(|(id, name)| (id.to_string(), name.clone())),
        )
        .map(|(value, label)| {
            let main = main.clone();
            let slug = if value.is_empty() {
                "none".to_string()
            } else {
                value.clone()
            };
            let on = form.task_id == value;
            button(format!("artifact-task-{slug}"), &label, on, cx).on_click(move |_, _, cx| {
                let value = value.clone();
                main.update(cx, |m, cx| m.set_form_task(value, cx)).ok();
            })
        });
    let (save, cancel) = (main.clone(), main.clone());
    let save_label = if form.editing.is_some() {
        "Save"
    } else {
        "Create"
    };
    tagged("artifact-form".to_string(), "Artifact form")
        .role(Role::Group)
        .flex_1()
        .min_h(px(0.))
        .id("artifact-form-scroll")
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap_2()
        .child(div().text_color(muted).child("Name"))
        .child(
            div().debug_selector(|| "artifact-name".to_string()).child(
                Input::new(&form.name)
                    .accessibility_id("artifact-name")
                    .aria_label("Name"),
            ),
        )
        .child(div().text_color(muted).child("Content type"))
        .child(div().flex().gap_1().children(types))
        .child(div().text_color(muted).child("Task"))
        .child(
            tagged("artifact-task".to_string(), "Task")
                .role(Role::Group)
                .max_h(px(120.))
                .id("artifact-task-scroll")
                .overflow_y_scroll()
                .flex()
                .flex_wrap()
                .gap_1()
                .children(tasks),
        )
        .child(div().text_color(muted).child("Body"))
        .child(
            div().debug_selector(|| "artifact-body".to_string()).child(
                Textarea::new(&form.body)
                    .accessibility_id("artifact-body")
                    .aria_label("Body"),
            ),
        )
        .child(
            div()
                .flex()
                .gap_1()
                .child(
                    button("artifact-save".to_string(), save_label, false, cx)
                        .when(!savable, |d| d.opacity(0.5))
                        .on_click(move |_, window, cx| {
                            save.update(cx, |m, cx| m.save_artifact(window, cx)).ok();
                        }),
                )
                .child(
                    button("artifact-cancel".to_string(), "Cancel", false, cx).on_click(
                        move |_, _, cx| {
                            cancel.update(cx, |m, cx| m.close_artifact_form(cx)).ok();
                        },
                    ),
                ),
        )
        .when_some(invalid, |d, error| {
            d.child(
                tagged("artifact-draft-error".to_string(), error.clone())
                    .role(Role::Label)
                    .text_color(theme.danger)
                    .child(error),
            )
        })
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn artifact(name: &str, content_type: &str, task_id: Option<i64>, body: &str) -> Artifact {
        Artifact {
            id: 1,
            project_id: 1,
            task_id,
            name: name.into(),
            content_type: content_type.into(),
            body: body.into(),
            created_at: "2026-01-01 00:00:00".into(),
            updated_at: "2026-01-01 00:00:00".into(),
        }
    }

    #[test]
    fn only_markdown_renders_natively() {
        assert_eq!(render_kind("text/markdown"), RenderKind::Markdown);
        assert_eq!(render_kind("text/html"), RenderKind::Web);
        assert_eq!(render_kind("image/svg+xml"), RenderKind::Web);
    }

    #[test]
    fn a_new_draft_is_html_and_a_stored_one_is_its_text() {
        let d = empty_draft();
        assert_eq!(
            (d.content_type.as_str(), d.task_id.as_str()),
            ("text/html", "")
        );
        let a = artifact("Plan", "text/markdown", Some(7), "# hi");
        assert_eq!(
            draft_from(&a),
            Draft {
                name: "Plan".into(),
                content_type: "text/markdown".into(),
                task_id: "7".into(),
                body: "# hi".into(),
            }
        );
        assert_eq!(
            draft_from(&artifact("a", "text/html", None, "b")).task_id,
            ""
        );
    }

    #[test]
    fn names_and_bodies_earn_the_stores_errors() {
        assert_eq!(name_error("  ").as_deref(), Some("a name is required"));
        assert_eq!(name_error(" ok "), None);
        assert_eq!(name_error(&"x".repeat(NAME_MAX)), None);
        assert_eq!(
            name_error(&"x".repeat(NAME_MAX + 1)).as_deref(),
            Some("a name is at most 200 characters")
        );
        // The bound is on the trimmed name, in characters.
        assert_eq!(name_error(&format!(" {} ", "é".repeat(NAME_MAX))), None);
        assert_eq!(body_error("\n \t").as_deref(), Some("a body is required"));
        assert_eq!(body_error(" x "), None);
        assert_eq!(body_error(&"x".repeat(BODY_MAX_BYTES)), None);
        // Bytes, not characters: 2-byte chars reach the cap in half the count.
        let big = "é".repeat(BODY_MAX_BYTES / 2 + 1);
        assert_eq!(
            body_error(&big),
            Some(format!(
                "body is at most {BODY_MAX_BYTES} bytes (currently {})",
                BODY_MAX_BYTES + 2
            ))
        );
        assert_eq!(content_type_error("text/html"), None);
        assert_eq!(
            content_type_error("text/plain").as_deref(),
            Some(
                "invalid content type \"text/plain\": must be one of text/html, image/svg+xml, text/markdown"
            )
        );
    }

    #[test]
    fn the_draft_error_is_the_first_of_name_body_type() {
        let mut d = empty_draft();
        assert_eq!(draft_error(&d).as_deref(), Some("a name is required"));
        d.name = "n".into();
        assert_eq!(draft_error(&d).as_deref(), Some("a body is required"));
        d.body = "b".into();
        assert_eq!(draft_error(&d), None);
        d.content_type = "x/y".into();
        assert!(draft_error(&d).unwrap().starts_with("invalid content type"));
    }

    #[test]
    fn the_patch_trims_the_name_keeps_the_body_and_unbinds_an_empty_task() {
        let d = Draft {
            name: "  Plan ".into(),
            content_type: "text/html".into(),
            task_id: "".into(),
            body: "  <p>x</p>\n".into(),
        };
        let p = patch(&d);
        assert_eq!(p.name, "Plan");
        assert_eq!(p.body, "  <p>x</p>\n");
        assert_eq!(p.task_id, None);
        let bound = Draft {
            task_id: "12".into(),
            ..d
        };
        assert_eq!(patch(&bound).task_id, Some(12));
    }

    #[test]
    fn dirty_is_judged_on_the_patch() {
        let a = artifact("Plan", "text/html", Some(3), "<p>x</p>");
        let same = draft_from(&a);
        assert!(!is_dirty(Some(&a), &same));
        // Whitespace the patch strips is not a change.
        let padded = Draft {
            name: " Plan ".into(),
            ..same.clone()
        };
        assert!(!is_dirty(Some(&a), &padded));
        for changed in [
            Draft {
                name: "Other".into(),
                ..same.clone()
            },
            Draft {
                body: "<p>y</p>".into(),
                ..same.clone()
            },
            Draft {
                content_type: "text/markdown".into(),
                ..same.clone()
            },
            Draft {
                task_id: "".into(),
                ..same.clone()
            },
        ] {
            assert!(is_dirty(Some(&a), &changed));
        }
        // A new artifact is dirty once anything is in it.
        assert!(!is_dirty(None, &empty_draft()));
        assert!(is_dirty(
            None,
            &Draft {
                body: "x".into(),
                ..empty_draft()
            }
        ));
        assert!(is_dirty(
            None,
            &Draft {
                task_id: "2".into(),
                ..empty_draft()
            }
        ));
    }

    #[test]
    fn the_url_is_the_render_route_and_the_view_shows_only_for_a_web_artifact_on_the_tab() {
        assert_eq!(
            render_url("http://127.0.0.1:7771/", 2, 5),
            "http://127.0.0.1:7771/api/projects/2/artifacts/5/render"
        );
        assert!(web_visible(true, true, false, false));
        assert!(!web_visible(false, true, false, false));
        assert!(!web_visible(true, false, false, false));
        assert!(!web_visible(true, true, true, false));
        assert!(!web_visible(true, true, false, true));
    }

    #[test]
    fn navigation_is_confined_to_blank_pages_and_artifact_render_routes() {
        let base = "http://127.0.0.1:7771";
        let ok = |u: &str| navigation_allowed(base, u);
        assert!(ok("about:blank"));
        assert!(ok("about:srcdoc"));
        assert!(ok(
            "http://127.0.0.1:7771/api/projects/2/artifacts/5/render"
        ));
        assert!(ok(
            "http://127.0.0.1:7771/api/projects/12/artifacts/5/render?x=1#top"
        ));
        assert!(navigation_allowed(
            "http://127.0.0.1:7771/",
            "http://127.0.0.1:7771/api/projects/2/artifacts/5/render"
        ));
        for bad in [
            "https://example.com/",
            "http://127.0.0.1:77711/api/projects/2/artifacts/5/render",
            "http://127.0.0.1:7771.evil.com/api/projects/2/artifacts/5/render",
            "http://127.0.0.1:7771@evil.com/api/projects/2/artifacts/5/render",
            "http://127.0.0.1:7771/api/projects/../x",
            "http://127.0.0.1:7771/api/projects/2/artifacts/../../../config",
            "http://127.0.0.1:7771/api/projects/2/artifacts/5/render/../../x",
            "http://127.0.0.1:7771/api/projects/2/artifacts/5/%2e%2e/x",
            "http://127.0.0.1:7771/api/projects/2/artifacts/5/render%2f",
            "http://127.0.0.1:7771/api/projects/2/artifacts/5\\render",
            "http://127.0.0.1:7771/api/projects/2/artifacts/5/render/",
            "http://127.0.0.1:7771/api/projects/2/artifacts/abc/render",
            "http://127.0.0.1:7771/api/projects/x/artifacts/5/render",
            "http://127.0.0.1:7771/api/projects//artifacts/5/render",
            "http://127.0.0.1:7771/api/projects/2/artifacts//render",
            "http://127.0.0.1:7771/api/projects/2/artifacts/5",
            "http://127.0.0.1:7771/api/projects/2/files/5/render",
            "http://127.0.0.1:7771/api/live/boards/5/render",
            "http://127.0.0.1:7771/api/projects/",
            "http://127.0.0.1:7771/api/tasks",
            "javascript:alert(1)",
            "data:text/html,hi",
            "file:///etc/passwd",
            "about:config",
            "",
        ] {
            assert!(!ok(bad), "{bad}");
        }
    }
}
