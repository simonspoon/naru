//! The project's Settings tab (task 2909): `projects/<id>/settings`, the port
//! of `frontend/src/pages/ProjectSettingsView.tsx`. Four sections: the project
//! folder (`local_path`, chosen with a native port of `DirBrowser.tsx`), the
//! shared notebook, the parent project and archiving.
//!
//! Reads are `Store::get_project` (a scoped read, as `naru project show`) and
//! `Store::list_projects_all` (the parent picker, archived projects included,
//! as the web's `listProjects(true)`). Every write is the `Store` call `naru
//! project update` / `archive` makes (`update_project` with a one-field
//! `ProjectPatch`, `archive_project`); the API handlers add only an access
//! gate, no side effect. The folder browser lists and creates directories
//! with `core::files::list_dir` / `create_dir`, the functions behind
//! `/api/fs/dirs`, on the background executor. Every write reloads the shell
//! (the nav shows names, the tree and folders), which reloads this tab.

use crate::board::describe;
use crate::panels::tagged;
use crate::theme;
use crate::{Main, route};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, InteractiveElement, IntoElement,
    ParentElement, Role, StatefulInteractiveElement, Styled, Subscription, WeakEntity, Window, div,
    px,
};
use gpui_component::ActiveTheme;
use gpui_component::input::{Input, InputEvent, InputState};
use naru::core::files::{self, CreateDirError};
use naru::core::{DirListing, Project, ProjectPatch, Store};
use std::collections::HashSet;

/// The route suffix of this tab.
pub const TAB: &str = "settings";

/// The `layout.json` panels key holding the folder last confirmed in the
/// browser (the web's `lastFolder.ts`, a localStorage key).
pub const LAST_FOLDER_KEY: &str = "settings-last-folder";

/// Every project under `id` (`projectTree.ts`'s `descendantIds`), cycle safe.
pub fn descendant_ids(all: &[Project], id: i64) -> Vec<i64> {
    let mut out = Vec::new();
    let mut seen = HashSet::from([id]);
    let mut stack = vec![id];
    while let Some(at) = stack.pop() {
        for child in all.iter().filter(|p| p.parent_id == Some(at)) {
            if seen.insert(child.id) {
                out.push(child.id);
                stack.push(child.id);
            }
        }
    }
    out
}

/// The projects `id` may be moved under: every project but itself and those
/// under it (`Store` would answer those with a `cycle`), in list order.
pub fn eligible_parents(all: &[Project], id: i64) -> Vec<&Project> {
    let under = descendant_ids(all, id);
    all.iter()
        .filter(|p| p.id != id && !under.contains(&p.id))
        .collect()
}

/// The folders the browser tries to open at, in order: the project's own
/// folder, the folder last confirmed here, then `$HOME`.
pub fn start_candidates(
    local_path: Option<&str>,
    last: Option<&str>,
    home: Option<&str>,
) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for p in [local_path, last, home].into_iter().flatten() {
        if !out.iter().any(|o| o == p) {
            out.push(p.to_string());
        }
    }
    out
}

/// The message `/api/fs/dirs` answers a failed create with.
pub fn create_dir_message(e: CreateDirError, parent: &str, name: &str) -> String {
    match e {
        CreateDirError::NotFound => format!("not_found: directory not found: {parent}"),
        CreateDirError::Validation(why) => format!("validation: {why}"),
        CreateDirError::Conflict => format!("conflict: already exists: {}", name.trim()),
    }
}

/// Which section a write (and its error) belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    Folder,
    Shared,
    Parent,
    Archive,
}

/// The folder browser (`DirBrowser.tsx`).
struct Browser {
    /// `None` while a listing is in flight.
    listing: Option<Result<DirListing, String>>,
    /// The new-folder name, while that field is open.
    new_name: Option<Entity<InputState>>,
    creating: bool,
    create_error: Option<String>,
    _subs: Vec<Subscription>,
}

/// What `Main` holds for the Settings tab.
#[derive(Default)]
pub struct Settings {
    /// The project the state below belongs to.
    project: Option<i64>,
    /// `None` until the first load answers.
    record: Option<Result<Project, String>>,
    /// Every project, archived included, for the parent picker.
    all: Vec<Project>,
    browser: Option<Browser>,
    /// The section whose write is in flight; a second write waits for it.
    busy: Option<Section>,
    /// The last failed write, under its section.
    error: Option<(Section, String)>,
    /// Bumped whenever the browser opens, moves or closes (and across a
    /// project switch): a listing or create answering for an older one is
    /// dropped.
    browser_gen: u64,
}

impl Settings {
    /// The project as last loaded.
    pub fn project(&self) -> Option<&Project> {
        self.record.as_ref()?.as_ref().ok()
    }

    /// The last failed write and its section.
    pub fn error(&self) -> Option<(Section, &str)> {
        self.error.as_ref().map(|(s, e)| (*s, e.as_str()))
    }

    /// The folder the browser shows; `None` when it is closed or loading.
    pub fn browsing(&self) -> Option<&str> {
        match self.browser.as_ref()?.listing.as_ref()? {
            Ok(l) => Some(&l.path),
            Err(_) => None,
        }
    }

    /// Whether a write is in flight.
    pub fn busy(&self) -> bool {
        self.busy.is_some()
    }

    /// Whether a browser answer for `(project, generation)` is still wanted.
    fn browser_current(&self, project: Option<i64>, generation: u64) -> bool {
        self.project == project && self.browser_gen == generation && self.browser.is_some()
    }
}

impl Main {
    /// The Settings tab's state.
    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    /// The project whose Settings tab is open, if it is.
    fn settings_project(&self) -> Option<i64> {
        let screen = self.screen();
        (route::project_tab(&screen) == Some(TAB))
            .then(|| route::project_id(&screen))
            .flatten()
    }

    /// Points the tab at the open project (dropping what it held when that
    /// changed) and loads it and the project list; nothing off the tab.
    pub(crate) fn load_settings(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(project) = self.settings_project() else {
            return;
        };
        if self.settings.project != Some(project) {
            self.settings = Settings {
                project: Some(project),
                browser_gen: self.settings.browser_gen + 1,
                ..Settings::default()
            };
        }
        let record = self.data.call(move |store| store.get_project(project));
        let all = self.data.call(|store| store.list_projects_all());
        cx.spawn_in(window, async move |this, cx| {
            let record = record.await.map_err(|e| describe(&e));
            let all = all.await;
            this.update(cx, |this, cx| {
                let s = &mut this.settings;
                if s.project != Some(project) {
                    return;
                }
                // A failed read keeps the project already loaded.
                match (record, &s.record) {
                    (Err(e), Some(Ok(_))) => {
                        eprintln!("naru-desktop: project settings reload failed: {e}")
                    }
                    (record, _) => s.record = Some(record),
                }
                match all {
                    Ok(all) => s.all = all,
                    Err(e) => eprintln!("naru-desktop: project list reload failed: {e}"),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Runs one project write through `Store`, then reloads the shell (and
    /// with it this tab). Archiving lands on the dashboard: the project just
    /// left the nav.
    fn settings_write(
        &mut self,
        section: Section,
        write: impl FnOnce(&mut Store, i64) -> naru::core::Result<Project> + Send + 'static,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(project) = self.settings.project else {
            return;
        };
        if self.settings.busy.is_some() {
            return;
        }
        self.settings.busy = Some(section);
        self.settings.error = None;
        let written = self.data.call(move |store| write(store, project));
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let written = written.await;
            this.update_in(cx, |this, window, cx| {
                // Only if the person is still on this project's tab.
                let here = this.settings_project() == Some(project);
                if this.settings.project == Some(project) {
                    this.settings.busy = None;
                    match &written {
                        // Shown at once, not after the reload: a click in
                        // between must not act on the old value.
                        Ok(p) => this.settings.record = Some(Ok(p.clone())),
                        Err(e) => this.settings.error = Some((section, describe(e))),
                    }
                }
                if section == Section::Archive && written.is_ok() && here {
                    this.open(route::GLOBALS[0].0.to_string(), window, cx);
                }
                this.reload(window, cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn save_settings_path(
        &mut self,
        path: Option<String>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let patch = ProjectPatch {
            local_path: Some(path),
            ..Default::default()
        };
        self.settings_write(
            Section::Folder,
            move |store, id| store.update_project(id, &patch),
            window,
            cx,
        );
    }

    fn save_settings_shared(&mut self, on: bool, window: &Window, cx: &mut Context<Self>) {
        let patch = ProjectPatch {
            shared_notebook: Some(on),
            ..Default::default()
        };
        self.settings_write(
            Section::Shared,
            move |store, id| store.update_project(id, &patch),
            window,
            cx,
        );
    }

    fn save_settings_parent(
        &mut self,
        parent: Option<i64>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let patch = ProjectPatch {
            parent_id: Some(parent),
            ..Default::default()
        };
        self.settings_write(
            Section::Parent,
            move |store, id| store.update_project(id, &patch),
            window,
            cx,
        );
    }

    fn archive_settings_project(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.settings_write(
            Section::Archive,
            |store, id| store.archive_project(id),
            window,
            cx,
        );
    }

    /// Opens the folder browser at the first of [`start_candidates`] that
    /// lists. A remembered folder that no longer does is forgotten.
    fn open_browser(&mut self, window: &Window, cx: &mut Context<Self>) {
        let local = self.settings.project().and_then(|p| p.local_path.clone());
        let last = self
            .layout
            .panels
            .get(LAST_FOLDER_KEY)
            .and_then(|v| v.as_str())
            .map(String::from);
        let home = std::env::var("HOME").ok();
        let candidates = start_candidates(local.as_deref(), last.as_deref(), home.as_deref());
        self.settings.browser_gen += 1;
        let (project, generation) = (self.settings.project, self.settings.browser_gen);
        self.settings.browser = Some(Browser {
            listing: None,
            new_name: None,
            creating: false,
            create_error: None,
            _subs: Vec::new(),
        });
        let task = cx.background_spawn(async move {
            let mut gone = Vec::new();
            for path in candidates {
                match files::list_dir(&path) {
                    Some(listing) => return (Ok(listing), gone),
                    None => gone.push(path),
                }
            }
            (Err("no folder to browse from".to_string()), gone)
        });
        cx.spawn_in(window, async move |this, cx| {
            let (listing, gone) = task.await;
            this.update(cx, |this, cx| {
                if !this.settings.browser_current(project, generation) {
                    return;
                }
                if last.as_ref().is_some_and(|l| gone.contains(l)) {
                    this.layout.panels.remove(LAST_FOLDER_KEY);
                    this.save();
                }
                if let Some(b) = this.settings.browser.as_mut() {
                    b.listing = Some(listing);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// Shows `path` in the open browser.
    fn browse_to(&mut self, path: String, window: &Window, cx: &mut Context<Self>) {
        let Some(b) = self.settings.browser.as_mut() else {
            return;
        };
        // A create on its way moves the browser itself when it lands.
        if b.creating {
            return;
        }
        b.listing = None;
        b.new_name = None;
        b.create_error = None;
        self.settings.browser_gen += 1;
        let (project, generation) = (self.settings.project, self.settings.browser_gen);
        let task = cx.background_spawn(async move {
            files::list_dir(&path).ok_or_else(|| format!("not_found: directory not found: {path}"))
        });
        cx.spawn_in(window, async move |this, cx| {
            let listing = task.await;
            this.update(cx, |this, cx| {
                if !this.settings.browser_current(project, generation) {
                    return;
                }
                if let Some(b) = this.settings.browser.as_mut() {
                    b.listing = Some(listing);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn close_browser(&mut self, cx: &mut Context<Self>) {
        self.settings.browser = None;
        self.settings.browser_gen += 1;
        cx.notify();
    }

    /// "Use this folder": remembers it, closes the browser and saves it.
    fn use_browsed_folder(&mut self, window: &Window, cx: &mut Context<Self>) {
        // Another write on its way would drop this one: wait for it.
        if self.settings.busy.is_some() {
            return;
        }
        let Some(path) = self.settings.browsing().map(String::from) else {
            return;
        };
        self.layout
            .panels
            .insert(LAST_FOLDER_KEY.to_string(), serde_json::json!(path));
        self.save();
        self.settings.browser = None;
        self.settings.browser_gen += 1;
        self.save_settings_path(Some(path), window, cx);
    }

    fn open_new_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let creating = self.settings.browser.as_ref().is_some_and(|b| b.creating);
        if self.settings.browsing().is_none() || creating {
            return;
        }
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("folder name"));
        let subs =
            vec![
                cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
                    if matches!(event, InputEvent::PressEnter { .. }) {
                        this.create_folder(window, cx);
                    }
                    cx.notify();
                }),
            ];
        input.update(cx, |i, cx| i.focus(window, cx));
        if let Some(b) = self.settings.browser.as_mut() {
            b.new_name = Some(input);
            b.create_error = None;
            b._subs = subs;
        }
        cx.notify();
    }

    fn close_new_folder(&mut self, cx: &mut Context<Self>) {
        if let Some(b) = self.settings.browser.as_mut() {
            b.new_name = None;
            b.create_error = None;
        }
        cx.notify();
    }

    /// Creates the named folder inside the one shown, then shows it.
    fn create_folder(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(parent) = self.settings.browsing().map(String::from) else {
            return;
        };
        let Some(b) = self.settings.browser.as_mut() else {
            return;
        };
        let Some(name) = b.new_name.as_ref().map(|n| n.read(cx).value().to_string()) else {
            return;
        };
        if b.creating || name.trim().is_empty() {
            return;
        }
        b.creating = true;
        b.create_error = None;
        let (project, generation) = (self.settings.project, self.settings.browser_gen);
        let task = cx.background_spawn(async move {
            files::create_dir(&parent, &name).map_err(|e| create_dir_message(e, &parent, &name))
        });
        cx.spawn_in(window, async move |this, cx| {
            let created = task.await;
            this.update_in(cx, |this, window, cx| {
                if !this.settings.browser_current(project, generation) {
                    return;
                }
                let Some(b) = this.settings.browser.as_mut() else {
                    return;
                };
                b.creating = false;
                match created {
                    Ok(entry) => this.browse_to(entry.path, window, cx),
                    Err(e) => b.create_error = Some(e),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }
}

/// A small tagged button (the artifacts' look); `on` marks it with a border
/// and the ` (selected)` label suffix.
fn button(id: String, label: &str, on: bool, cx: &App) -> gpui::Stateful<gpui::Div> {
    let aria = if on {
        format!("{label} (selected)")
    } else {
        label.to_string()
    };
    theme::button(tagged(id, aria), on, true, cx).child(label.to_string())
}

fn label(id: &str, text: String) -> gpui::Stateful<gpui::Div> {
    tagged(id.to_string(), text.clone())
        .role(Role::Label)
        .child(text)
}

/// One section: heading (`h2`, 1rem / 600 `--text-h`), hint (.8rem muted), body
/// and its error. No rule under it: the web spaces sections by 2.5rem.
fn section(
    title: &str,
    hint: Option<&str>,
    error: Option<&str>,
    body: impl IntoElement,
    cx: &App,
) -> gpui::Div {
    let theme = cx.theme();
    div()
        .flex()
        .flex_col()
        .gap_2()
        .child(crate::prefs::heading_h(title, cx))
        .when_some(hint, |d, hint| {
            d.child(crate::prefs::muted(hint.to_string(), cx))
        })
        .child(body)
        .when_some(error.map(String::from), |d, error| {
            d.child(label("settings-error", error.clone()).text_color(theme.danger))
        })
}

/// The Settings tab of the open project, or `None` on any other screen.
pub fn render(main: &WeakEntity<Main>, state: &Main, cx: &App) -> Option<AnyElement> {
    let id = state.settings_project()?;
    let s = &state.settings;
    let theme = cx.theme();
    let muted = theme.muted_foreground;
    let project = match &s.record {
        None => return Some(div().child("Loading…").into_any_element()),
        Some(Err(e)) => {
            return Some(
                label("settings-error", format!("Could not load the project: {e}"))
                    .text_color(theme.danger)
                    .into_any_element(),
            );
        }
        Some(Ok(p)) => p,
    };
    let error_in = |section: Section| s.error().filter(|(at, _)| *at == section).map(|(_, e)| e);
    let busy = s.busy.is_some();

    // Folder.
    let folder = if let Some(b) = &s.browser {
        browser(main, b, cx)
    } else {
        let (choose, clear) = (main.clone(), main.clone());
        let value = project
            .local_path
            .clone()
            .unwrap_or_else(|| "no folder linked".to_string());
        let (choose_button, clear_button) = (
            button(
                "settings-folder-choose".to_string(),
                "Choose folder…",
                false,
                cx,
            )
            .on_click(move |_, window, cx| {
                choose.update(cx, |m, cx| m.open_browser(window, cx)).ok();
            }),
            project.local_path.is_some().then(|| {
                button("settings-folder-clear".to_string(), "Clear", false, cx).on_click(
                    move |_, window, cx| {
                        clear
                            .update(cx, |m, cx| m.save_settings_path(None, window, cx))
                            .ok();
                    },
                )
            }),
        );
        // `.dir-picker-field`: the value (mono, .85rem) and the buttons in one
        // wrapping row, 34rem at most.
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .max_w(px(544.))
            .child(
                label("settings-folder", value)
                    .flex_1()
                    .min_w(px(0.))
                    .font_family(theme::tokens::FONT_MONO)
                    .text_size(theme::tokens::TEXT_SM)
                    .when(project.local_path.is_none(), |d| d.text_color(muted)),
            )
            .child(choose_button)
            .children(clear_button)
            .into_any_element()
    };

    // Shared notebook.
    let shared_on = project.shared_notebook;
    let toggle = main.clone();
    let shared = tagged(
        "settings-shared".to_string(),
        format!(
            "Share this project's notebook with the folders under it: {}",
            if shared_on { "on" } else { "off" }
        ),
    )
    .role(Role::Switch)
    .flex()
    .items_center()
    .gap_2()
    .on_click(move |_, window, cx| {
        toggle
            .update(cx, |m, cx| m.save_settings_shared(!shared_on, window, cx))
            .ok();
    })
    .child(
        div()
            .w(px(16.))
            .h(px(16.))
            .rounded(theme.radius)
            .border_1()
            .border_color(theme.border)
            .when(shared_on, |d| d.bg(theme.primary)),
    )
    .child("Share this project's notebook with the folders under it");

    // Parent.
    let options = std::iter::once((None, "— top level —".to_string()))
        .chain(
            eligible_parents(&s.all, id)
                .into_iter()
                .map(|p| (Some(p.id), p.name.clone())),
        )
        .map(|(parent, name)| {
            let main = main.clone();
            let slug = parent.map_or_else(|| "top".to_string(), |p| p.to_string());
            button(
                format!("settings-parent-{slug}"),
                &name,
                project.parent_id == parent,
                cx,
            )
            .on_click(move |_, window, cx| {
                main.update(cx, |m, cx| m.save_settings_parent(parent, window, cx))
                    .ok();
            })
        });
    let parents = div()
        .id("settings-parents")
        .max_h(px(240.))
        .overflow_y_scroll()
        .flex()
        .flex_wrap()
        .gap_1()
        .children(options);

    // Archive. An archived project's tab is not reachable here (the nav lists
    // none), so only archiving is offered.
    let archive = main.clone();
    let archive_button = button("settings-archive".to_string(), "Archive project", false, cx)
        .text_size(crate::prefs::TEXT_HINT)
        .on_click(move |_, window, cx| {
            archive
                .update(cx, |m, cx| m.archive_settings_project(window, cx))
                .ok();
        });

    Some(
        tagged("settings".to_string(), "Project settings")
            .role(Role::Group)
            .id("settings-scroll")
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scroll()
            .w_full()
            .max_w(px(960.))
            .p(theme::tokens::SPACE_1)
            .flex()
            .flex_col()
            .gap(theme::tokens::SPACE_2_5)
            .when(busy, |d| d.opacity(0.6))
            .child(section(
                "Project folder",
                Some("The working folder the Files, Git, Terminal and Agents surfaces open in."),
                error_in(Section::Folder),
                folder,
                cx,
            ))
            .child(section(
                "Shared notebook",
                Some(
                    "Every folder under the project folder — a git repo or not, however deep — \
                     uses this project's notebook, even a repo bound to another project. The \
                     nearest shared folder wins.",
                ),
                error_in(Section::Shared),
                shared,
                cx,
            ))
            .child(section(
                "Parent project",
                None,
                error_in(Section::Parent),
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(crate::prefs::muted("parent project", cx))
                    .child(parents),
                cx,
            ))
            // `.project-danger`: the button row at .8rem and 0.6 opacity, 1 on
            // hover; the heading and a refusal stay at full strength.
            .child(section(
                "Archive",
                None,
                error_in(Section::Archive),
                div()
                    .id("settings-archive-section")
                    .flex()
                    .text_size(crate::prefs::TEXT_HINT)
                    .opacity(0.6)
                    .hover(|s| s.opacity(1.))
                    .child(archive_button),
                cx,
            ))
            .into_any_element(),
    )
}

/// The folder browser: the folder shown, up / new folder / use / cancel, the
/// new-folder field and the subfolders.
fn browser(main: &WeakEntity<Main>, b: &Browser, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let listing = b.listing.as_ref();
    let shown = listing.and_then(|l| l.as_ref().ok());
    let path = match listing {
        None => "…".to_string(),
        Some(Ok(l)) => l.path.clone(),
        Some(Err(_)) => String::new(),
    };
    let parent = shown.and_then(|l| l.parent.clone());
    let (up, new, use_it, cancel) = (main.clone(), main.clone(), main.clone(), main.clone());
    let actions = div()
        .flex()
        .gap_1()
        .child(
            button("settings-browser-up".to_string(), "↑ Up", false, cx)
                .when(parent.is_none(), |d| d.opacity(0.5))
                .on_click(move |_, window, cx| {
                    if let Some(p) = parent.clone() {
                        up.update(cx, |m, cx| m.browse_to(p, window, cx)).ok();
                    }
                }),
        )
        .child(
            button("settings-browser-new".to_string(), "New folder", false, cx).on_click(
                move |_, window, cx| {
                    new.update(cx, |m, cx| m.open_new_folder(window, cx)).ok();
                },
            ),
        )
        .child(
            button(
                "settings-browser-use".to_string(),
                "Use this folder",
                false,
                cx,
            )
            .on_click(move |_, window, cx| {
                use_it
                    .update(cx, |m, cx| m.use_browsed_folder(window, cx))
                    .ok();
            }),
        )
        .child(
            button("settings-browser-cancel".to_string(), "Cancel", false, cx).on_click(
                move |_, _, cx| {
                    cancel.update(cx, |m, cx| m.close_browser(cx)).ok();
                },
            ),
        );
    let new_folder = b.new_name.as_ref().map(|input| {
        let (create, close) = (main.clone(), main.clone());
        div()
            .flex()
            .items_center()
            .gap_1()
            .child(
                div()
                    .w(px(240.))
                    .debug_selector(|| "settings-browser-name".to_string())
                    .child(
                        Input::new(input)
                            .accessibility_id("settings-browser-name")
                            .aria_label("Folder name"),
                    ),
            )
            .child(
                button("settings-browser-create".to_string(), "Create", false, cx).on_click(
                    move |_, window, cx| {
                        create.update(cx, |m, cx| m.create_folder(window, cx)).ok();
                    },
                ),
            )
            .child(
                button("settings-browser-close".to_string(), "Cancel", false, cx).on_click(
                    move |_, _, cx| {
                        close.update(cx, |m, cx| m.close_new_folder(cx)).ok();
                    },
                ),
            )
    });
    let error = b
        .create_error
        .clone()
        .or_else(|| listing.and_then(|l| l.as_ref().err().cloned()));
    let rows = shown
        .into_iter()
        .flat_map(|l| l.entries.iter().enumerate())
        .map(|(i, entry)| {
            let main = main.clone();
            let to = entry.path.clone();
            tagged(format!("settings-dir-{i}"), entry.name.clone())
                .px_2()
                .py_1()
                .rounded(theme.radius)
                .hover(|s| s.bg(theme.list_active))
                .on_click(move |_, window, cx| {
                    let to = to.clone();
                    main.update(cx, |m, cx| m.browse_to(to, window, cx)).ok();
                })
                .child(format!("{}/", entry.name))
        });
    tagged("settings-browser".to_string(), "Folder browser")
        .role(Role::Group)
        .flex()
        .flex_col()
        .gap_2()
        .p_2()
        .rounded(theme.radius)
        .border_1()
        .border_color(theme.border)
        .child(label("settings-browser-path", path))
        .child(actions)
        .children(new_folder)
        .when_some(error, |d, e| {
            d.child(label("settings-browser-error", e.clone()).text_color(theme.danger))
        })
        .child(
            div()
                .id("settings-browser-list")
                .max_h(px(260.))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .children(rows),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(id: i64, parent_id: Option<i64>) -> Project {
        Project {
            id,
            name: format!("P{id}"),
            description: None,
            root_commit: None,
            local_path: None,
            archived: false,
            sort_order: id as f64,
            parent_id,
            shared_notebook: false,
            previous_paths: Vec::new(),
            run_profile: None,
        }
    }

    #[test]
    fn a_project_cannot_move_under_itself_or_its_descendants() {
        // 1 ─ 2 ─ 3, 4 top level, 5 under 4.
        let all = vec![
            project(1, None),
            project(2, Some(1)),
            project(3, Some(2)),
            project(4, None),
            project(5, Some(4)),
        ];
        assert_eq!(descendant_ids(&all, 1), vec![2, 3]);
        assert_eq!(descendant_ids(&all, 3), Vec::<i64>::new());
        let ids = |id| {
            eligible_parents(&all, id)
                .iter()
                .map(|p| p.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(1), vec![4, 5]);
        assert_eq!(ids(2), vec![1, 4, 5]);
        assert_eq!(ids(4), vec![1, 2, 3]);
    }

    #[test]
    fn descendants_survive_a_cycle_in_the_data() {
        let all = vec![project(1, Some(2)), project(2, Some(1))];
        assert_eq!(descendant_ids(&all, 1), vec![2]);
        assert!(eligible_parents(&all, 1).is_empty());
    }

    #[test]
    fn the_browser_starts_at_the_project_folder_then_the_last_then_home() {
        assert_eq!(
            start_candidates(Some("/a"), Some("/b"), Some("/h")),
            vec!["/a", "/b", "/h"]
        );
        assert_eq!(start_candidates(None, Some("/h"), Some("/h")), vec!["/h"]);
        assert_eq!(start_candidates(None, None, None), Vec::<String>::new());
    }

    #[test]
    fn a_failed_create_reads_as_the_api_answers_it() {
        assert_eq!(
            create_dir_message(CreateDirError::Conflict, "/p", " x "),
            "conflict: already exists: x"
        );
        assert_eq!(
            create_dir_message(CreateDirError::NotFound, "/p", "x"),
            "not_found: directory not found: /p"
        );
        assert_eq!(
            create_dir_message(CreateDirError::Validation("bad"), "/p", "x"),
            "validation: bad"
        );
    }
}
