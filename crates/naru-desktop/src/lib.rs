//! Naru's native desktop app. Phase 2 (task 2892): the dev guard, the data
//! layer, the serve client and layout storage. Phase 3 (task 2893): the app
//! shell, a dock with the nav on the left and the current screen in the
//! center, the project switcher, keyboard navigation and the person's theme.
//! Phase 4 (task 2894): the project board and its task panel. Phase 5 (task
//! 2895): the inbox and the knowledge base. Phase 6 (task 2896): the live hub
//! over serve (`live`, `hotkey`) and native live audio (`audio`, `devices`,
//! `caption`, `resample`) and its whiteboard (`whiteboard`, a web view). Phase 7
//! (task 2897): the CC Dashboard (`cc`) and a session's detail (`cc_session`);
//! phase 8 (task 2906): the Agent watcher (`watcher`, `orbit_layout`); task 2907: Ambient
//! (`ambient`); task 2908: the project's Artifacts tab (`artifacts`, with a
//! native tab row on every project screen); task 2909: the project's Settings
//! tab (`settings`); task 2910: the global Settings screen (`prefs`); task 2911: the Library (`library`, `scripts`); task 2912: the Workflows screens (`workflows`); task 2918: the phase-9
//! Files, Git and Terminal routes (`files`, `git_view`, `terminal`, placeholders); every other
//! screen is still a placeholder. See `docs/desktop.md`.

pub mod agent_cards;
pub mod agents_panel;
pub mod ambient;
pub mod artifacts;
pub mod audio;
pub mod board;
pub mod caption;
pub mod capture;
pub mod cc;
pub mod cc_session;
pub mod data;
pub mod devices;
pub mod dock_layouts;
pub mod files;
pub mod git_view;
pub mod guard;
pub mod header;
pub mod hotkey;
pub mod icons;
pub mod inbox;
pub mod inbox_speech;
pub mod ink;
pub mod kb;
pub mod kb_front;
pub mod layout;
pub mod library;
pub mod library_bundle;
pub mod library_hooks;
pub mod live;
pub mod nav_order;
pub mod orbit_layout;
mod panels;
pub mod panes;
pub mod plugin_panes;
pub mod plugins;
pub mod prefs;
pub mod projects_pane;
pub mod resample;
pub mod route;
pub mod scripts;
pub mod serve;
pub mod settings;
pub mod sim_input;
pub mod terminal;
pub mod theme;
pub mod tool_burst;
pub mod watcher;
pub mod wf_model;
pub mod whiteboard;
pub mod workflow_canvas;
pub mod workflows;

use data::{Changes, Data};
use futures::StreamExt;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, AppContext, Bounds, BoxShadow, Context, Entity, FocusHandle, FontWeight, Global,
    HighlightStyle, Hsla, InteractiveElement, IntoElement, KeyBinding, MouseButton, ParentElement,
    Render, Role, StatefulInteractiveElement, Styled, StyledText, Subscription, Window,
    WindowAppearance, WindowBounds, WindowHandle, WindowOptions, actions, div, point, px, relative,
    rgb, size,
};
use gpui_component::dock::{
    DockArea, DockAreaState, DockEvent, DockPlacement, DockSkin, PanelState, PanelStyle,
    panel_handle, register_panel,
};
use gpui_component::input::{
    Enter, Escape, Input, InputEvent, InputState, MoveDown, MoveUp, Paste,
};
use gpui_component::{ActiveTheme, Root};
use layout::Layout;
use naru::core::{Project, ProjectPatch};
use nav_order::{NAV_KEY, NavPref, Node, Zone};
use panels::{NAV, NavPanel, SCREEN, ScreenPanel, Shell, tagged};
use std::path::PathBuf;
use theme::tokens;

pub const TITLE: &str = "Naru";

/// A saved window narrower or shorter than this is not restored.
const MIN_WINDOW: f32 = 200.;

/// Bumped when the panels or their arrangement change in a way an older
/// saved dock cannot express; a dock saved at another version is not loaded.
/// 2 (task 2977): the web's `talk` layout of tiled, tabbed panes replaced the
/// nav-and-screen pair.
pub const DOCK_VERSION: usize = 2;

/// Where the dock state lives in `Layout::panels`.
pub const DOCK_KEY: &str = "dock";

/// The nav's width the first time.
pub const NAV_WIDTH: f32 = 240.;

actions!(naru_desktop, [OpenSwitcher, NavUp, NavDown, NavOpen]);

/// Marks that `init` ran on this app.
struct Ready;

impl Global for Ready {}

/// Key bindings and the dock's panel builders, once per app.
fn init(cx: &mut App) {
    if cx.has_global::<Ready>() {
        return;
    }
    cx.set_global(Ready);
    cx.bind_keys([
        KeyBinding::new("cmd-k", OpenSwitcher, Some("Shell")),
        KeyBinding::new("up", NavUp, Some("Nav")),
        KeyBinding::new("down", NavDown, Some("Nav")),
        KeyBinding::new("enter", NavOpen, Some("Nav")),
        KeyBinding::new("escape", Escape, Some("TaskPanel")),
        KeyBinding::new("escape", Escape, Some("WorkflowAdd")),
        // A pasted image stages on the create-task form even when no field
        // has the focus (the fields bind paste themselves).
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-v", Paste, Some("CreateTask")),
        #[cfg(not(target_os = "macos"))]
        KeyBinding::new("ctrl-v", Paste, Some("CreateTask")),
        // A picture pasted on the focused whiteboard (task 2984).
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-v", Paste, Some("LiveBoard")),
        #[cfg(not(target_os = "macos"))]
        KeyBinding::new("ctrl-v", Paste, Some("LiveBoard")),
        KeyBinding::new("escape", Escape, Some(files::editor::GOTO_CONTEXT)),
    ]);
    cx.bind_keys(files::editor::key_bindings());
    cx.bind_keys(projects_pane::key_bindings());
    register_panel(cx, NAV, |_, _, cx| panel_handle(cx.new(NavPanel::new)));
    register_panel(cx, SCREEN, |_, _, cx| {
        panel_handle(cx.new(ScreenPanel::new))
    });
    register_panel(cx, terminal::dock::PANEL, |_, _, cx| {
        panel_handle(cx.new(terminal::dock::TerminalPanel::new))
    });
    panes::register(cx);
    plugin_panes::register(cx);
}

/// The project switcher overlay (cmd-k).
struct Switcher {
    input: Entity<InputState>,
    query: String,
    highlight: usize,
    _subs: Vec<Subscription>,
}

/// One row of the nav: a route, its label, and for a project its place in the
/// tree.
pub(crate) struct NavRow {
    pub route: String,
    pub label: String,
    pub depth: usize,
    /// `Some(collapsed)` for a project with children, which gets a control.
    pub subtree: Option<bool>,
}

/// The main window's content.
pub struct Main {
    data: Data,
    /// `None` while the first load is in flight.
    projects: Option<Result<Vec<Project>, String>>,
    /// The `theme` setting and the active custom theme, as last loaded.
    theme_setting: Option<String>,
    theme_custom: Option<naru::core::Theme>,
    /// `appearance.nav-mark` and `appearance.mark-skin`, as last loaded, and
    /// when the nav mark's animation clock started.
    nav_mark: bool,
    mark_skin: Option<String>,
    mark_clock: std::time::Instant,
    /// The theme last applied, so an unchanged one is not applied again.
    applied: Option<naru::core::Theme>,
    layout: Layout,
    layout_path: PathBuf,
    board: board::Board,
    dashboard: cc::Dashboard,
    cc_session: cc_session::SessionView,
    inbox: inbox::Inbox,
    kb: kb::Kb,
    live: live::Live,
    watcher: watcher::Watcher,
    ambient: ambient::Ambient,
    artifacts: artifacts::Artifacts,
    settings: settings::Settings,
    prefs: prefs::Prefs,
    library: library::Library,
    scripts: scripts::Scripts,
    workflows: workflows::Workflows,
    files: files::Files,
    git: git_view::GitView,
    terminal: terminal::Terminal,
    /// The plugin list and the plugin panes (task 3029).
    plugins: plugin_panes::Plugins,
    dock: Entity<DockArea>,
    /// The names of the panels the dock held when it last changed (task 2977).
    docked: std::collections::HashSet<String>,
    /// The panels in a closed dock, and the ones that are their group's shown
    /// tab (`Panel::set_active`); `pane_visible` reads both.
    hidden_panels: std::collections::HashSet<String>,
    active_panels: std::collections::HashSet<&'static str>,
    /// The shell header's `⋯` menu is open.
    panels_menu: bool,
    /// The saved dock layouts (task 2981) and the header bar's state.
    dock_layouts: dock_layouts::Store,
    layout_bar: dock_layouts::Bar,
    /// The Projects panel's counts, as last loaded.
    project_counts: Option<Vec<naru::core::ProjectCounts>>,
    /// The Projects pane's preferences, projects and filter (task 2983).
    projects_pane: projects_pane::ProjectsPane,
    /// The nav's focus; `Shell` hands the same handle to the nav panel.
    nav_focus: FocusHandle,
    /// Where keys go while the nav is hidden: its own handle is not drawn
    /// then, and cmd-k must still reach the shell.
    shell_focus: FocusHandle,
    /// The nav row up/down moved to (a route); `None` follows the screen.
    cursor: Option<String>,
    /// The nav's saved arrangement (task 2943): collapsed subtrees, hidden.
    nav_pref: NavPref,
    /// The "Projects" header's fold; ephemeral, as the web's `useState`.
    projects_open: bool,
    /// The target of a project row being dragged over the nav.
    nav_hint: Option<(i64, Zone)>,
    /// Why the last drop did not write; cleared by the next one that does.
    nav_error: Option<String>,
    switcher: Option<Switcher>,
    /// The header's version, project switcher, inbox badge and usage chips.
    header: header::State,
    _subs: Vec<Subscription>,
}

impl Main {
    fn new(
        data: Data,
        mut changes: Changes,
        mut layout: Layout,
        layout_path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        // An older build saved `terminal` as the screen: it is the dock
        // panel now, so open the dashboard and reveal the panel.
        let legacy_terminal = layout.screen == terminal::ROUTE;
        if legacy_terminal {
            layout.screen = route::GLOBALS[0].0.to_string();
        }
        // Another process committed: load again.
        cx.spawn_in(window, async move |this, cx| {
            while changes.next().await.is_some() {
                if this
                    .update_in(cx, |this, window, cx| this.reload(window, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        let mut subs = vec![
            cx.observe_window_bounds(window, |this, window, _| {
                // A maximized or fullscreen window keeps the last windowed rect.
                let WindowBounds::Windowed(frame) = window.window_bounds() else {
                    return;
                };
                let content = window.viewport_size();
                let rect = layout::Rect {
                    x: frame.origin.x.into(),
                    y: frame.origin.y.into(),
                    w: content.width.into(),
                    h: content.height.into(),
                };
                if this.layout.window != Some(rect) {
                    this.layout.window = Some(rect);
                    this.save();
                }
            }),
            // `system` follows the window.
            cx.observe_window_appearance(window, |this, window, cx| this.apply_theme(window, cx)),
            // The Git tab reads again when the window comes to the front.
            cx.observe_window_activation(window, |this, window, cx| {
                this.git_window_active(window, cx)
            }),
        ];
        // The panels the dock builds (now, or from the saved layout) find
        // this shell here.
        let nav_focus = cx.focus_handle();
        let main = cx.weak_entity();
        cx.set_global(Shell {
            main,
            nav_focus: nav_focus.clone(),
        });
        let nav_pref = NavPref::from_value(layout.panels.get(NAV_KEY));
        // The dock saved before layouts existed is Talk's arrangement; the
        // active layout's is the one to open on.
        let dock_layouts = dock_layouts::Store::load(
            layout.panels.get(dock_layouts::LAYOUTS_KEY),
            layout.panels.get(DOCK_KEY),
        );
        match dock_layouts.active().state.clone() {
            Some(state) => layout.panels.insert(DOCK_KEY.to_string(), state),
            None => layout.panels.remove(DOCK_KEY),
        };
        let preset = if dock_layouts.active().builtin {
            dock_layouts.active().id.clone()
        } else {
            dock_layouts::DEFAULT_ID.to_string()
        };
        let dock = build_dock(&layout, nav_pref.hidden, &preset, window, cx);
        let projects_pane = projects_pane::ProjectsPane::new(
            projects_pane::PanePref::from_value(layout.panels.get(projects_pane::KEY)),
            window,
            cx,
        );
        subs.push(cx.subscribe(&dock, |this, _, event: &DockEvent, cx| {
            if matches!(event, DockEvent::LayoutChanged) {
                this.store_dock(cx);
                // The `⋯` menu marks what is open.
                cx.notify();
            }
        }));
        let auto_send = Main::auto_send_saved(&layout);
        let mut this = Main {
            data,
            projects: None,
            theme_setting: None,
            theme_custom: None,
            nav_mark: true,
            mark_skin: None,
            mark_clock: std::time::Instant::now(),
            applied: None,
            layout,
            layout_path,
            board: board::Board::new(cx),
            dashboard: cc::Dashboard::default(),
            cc_session: cc_session::SessionView::default(),
            inbox: inbox::Inbox::new(),
            kb: kb::Kb::new(),
            live: live::Live::new(window, cx, auto_send),
            watcher: watcher::Watcher::default(),
            ambient: ambient::Ambient::default(),
            artifacts: artifacts::Artifacts::new(),
            settings: settings::Settings::default(),
            prefs: prefs::Prefs::default(),
            library: library::Library::default(),
            scripts: scripts::Scripts::default(),
            workflows: workflows::Workflows::default(),
            files: files::Files::default(),
            git: git_view::GitView::default(),
            terminal: terminal::Terminal::default(),
            plugins: Default::default(),
            dock,
            docked: Default::default(),
            hidden_panels: Default::default(),
            active_panels: Default::default(),
            panels_menu: false,
            dock_layouts,
            layout_bar: Default::default(),
            project_counts: None,
            projects_pane,
            nav_focus,
            shell_focus: cx.focus_handle(),
            cursor: None,
            nav_pref,
            projects_open: true,
            nav_hint: None,
            nav_error: None,
            switcher: None,
            header: Default::default(),
            _subs: subs,
        };
        // The dock the person sees is the one saved, first launch included.
        this.store_dock(cx);
        // No flash of the wrong theme while the first load is in flight.
        this.apply_theme(window, cx);
        this.focus_nav(window, cx);
        this.reload(window, cx);
        // The kb is files, not the db: `reload` leaves it alone.
        this.make_ask_input(window, cx);
        this.load_kb(window, cx);
        this.load_dashboard(window, cx);
        this.load_prefs(prefs::Source::Open, window, cx);
        this.load_library(window, cx);
        this.load_scripts(window, cx);
        this.load_workflows(window, cx);
        if legacy_terminal {
            cx.defer_in(window, |this, window, cx| this.reveal_terminal(window, cx));
        }
        this
    }

    fn save(&self) {
        if let Err(e) = self.layout.save(&self.layout_path) {
            eprintln!("naru-desktop: layout not saved: {e}");
        }
    }

    /// Writes the dock's state into the layout file when it changed.
    fn store_dock(&mut self, cx: &mut Context<Self>) {
        self.sync_terminal_panel(cx);
        let dumped = self.dock.read(cx).dump(cx);
        self.sync_docked(&dumped);
        let Ok(state) = serde_json::to_value(dumped) else {
            return;
        };
        // The nav is hidden exactly when its dock is closed, however it got
        // closed, so the flag the next launch reads is never stale.
        let hidden = self.nav_closed(cx);
        let mut changed = self.layout.panels.get(DOCK_KEY) != Some(&state);
        // An edit of the dock lands in the active layout, live.
        if self.dock_layouts.update_active(state.clone()) {
            self.layout.panels.insert(
                dock_layouts::LAYOUTS_KEY.to_string(),
                self.dock_layouts.to_value(),
            );
            changed = true;
        }
        if self.layout.panels.get(DOCK_KEY) != Some(&state) {
            self.layout.panels.insert(DOCK_KEY.to_string(), state);
        }
        if self.nav_pref.hidden != hidden {
            self.nav_pref.hidden = hidden;
            changed = true;
        }
        if changed {
            self.save_nav_pref();
        }
    }

    /// Whether the nav's dock (the left one) is closed. A saved layout with
    /// no left dock (the nav moved elsewhere) has nothing to close.
    fn nav_closed(&self, cx: &App) -> bool {
        let dock = self.dock.read(cx);
        dock.has_dock(DockPlacement::Left) && !dock.is_dock_open(DockPlacement::Left)
    }

    /// Writes the nav's arrangement and the layout with it.
    fn save_nav_pref(&mut self) {
        self.layout
            .panels
            .insert(NAV_KEY.to_string(), self.nav_pref.to_value());
        self.save();
    }

    /// Shows or hides the nav: its dock opens or closes, and `store_dock`
    /// (on the dock's `LayoutChanged`) saves the flag.
    pub(crate) fn toggle_nav(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dock
            .update(cx, |d, cx| d.toggle_dock(DockPlacement::Left, window, cx));
        self.focus_nav(window, cx);
        cx.notify();
    }

    /// Focus on the nav, or on the shell while the nav is hidden.
    fn focus_nav(&self, window: &mut Window, cx: &mut App) {
        let handle = if self.nav_closed(cx) {
            &self.shell_focus
        } else {
            &self.nav_focus
        };
        window.focus(handle, cx);
    }

    /// The projects as the nav's tree reads them.
    fn nav_nodes(&self) -> Vec<Node> {
        self.project_list().iter().map(Node::from).collect()
    }

    /// Opens every collapsed ancestor of `id`, so a row that is the open one
    /// can be seen.
    fn reveal_project(&mut self, id: i64) {
        let ancestors = nav_order::ancestor_ids(&self.nav_nodes(), id);
        if let Some(open) = nav_order::expand_ancestors(&self.nav_pref.collapsed, &ancestors) {
            self.nav_pref.collapsed = open;
            self.save_nav_pref();
        }
    }

    pub(crate) fn toggle_subtree(&mut self, id: i64, cx: &mut Context<Self>) {
        self.nav_pref.collapsed = nav_order::toggle_collapsed(&self.nav_pref.collapsed, id);
        self.save_nav_pref();
        cx.notify();
    }

    pub(crate) fn toggle_projects(&mut self, cx: &mut Context<Self>) {
        self.projects_open = !self.projects_open;
        cx.notify();
    }

    /// A dragged row is over (`Some`) or no longer over (`None`) project
    /// `id`'s row, in `zone`; drawn as the drop's feedback.
    pub(crate) fn nav_hover(&mut self, id: i64, zone: Option<Zone>, cx: &mut Context<Self>) {
        let hint = match zone {
            Some(zone) => Some((id, zone)),
            None => self.nav_hint.filter(|(over, _)| *over != id),
        };
        if self.nav_hint != hint {
            self.nav_hint = hint;
            cx.notify();
        }
    }

    /// `dragged` was dropped on `over`: one `Store::update_project` carrying
    /// the parent and the order, then the list is read again (the data
    /// thread's `Changes` does not fire for this app's own write).
    pub(crate) fn nav_drop(
        &mut self,
        dragged: i64,
        over: i64,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let hint = self.nav_hint.take();
        cx.notify();
        let Some((_, zone)) = hint.filter(|(id, _)| *id == over) else {
            return;
        };
        let Some(intent) = nav_order::drop_intent_for(&self.nav_nodes(), dragged, over, zone)
        else {
            return;
        };
        // Nesting into a collapsed row would drop the project out of sight.
        if zone == Zone::Into
            && let Some(open) = nav_order::expand_ancestors(&self.nav_pref.collapsed, &[over])
        {
            self.nav_pref.collapsed = open;
            self.save_nav_pref();
        }
        let wrote = self.data.call(move |store| {
            store.update_project(
                dragged,
                &ProjectPatch {
                    parent_id: Some(intent.parent_id),
                    sort_order: Some(intent.sort_order),
                    ..Default::default()
                },
            )
        });
        cx.spawn_in(window, async move |this, cx| {
            let wrote = wrote.await.map(|_| ()).map_err(|e| e.to_string());
            this.update_in(cx, |this, window, cx| {
                this.nav_error = wrote.err();
                this.reload(window, cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn reload(&mut self, window: &Window, cx: &mut Context<Self>) {
        // The list `naru project list` prints, and the appearance the
        // settings page edits.
        self.load_board(window, cx);
        self.load_inbox(window, cx);
        self.load_watcher(false, window, cx);
        self.load_ambient(cx);
        self.load_artifacts(window, cx);
        self.load_settings(window, cx);
        self.load_prefs(prefs::Source::Changes, window, cx);
        self.load_library(window, cx);
        self.load_scripts(window, cx);
        self.load_workflows(window, cx);
        self.load_files(window, cx);
        self.load_git(window, cx);
        self.sync_terminal(window, cx);
        self.load_project_counts(window, cx);
        let projects = self.data.call(|store| store.list_projects());
        let appearance = self
            .data
            .call(|store| Ok(naru::core::theme::appearance(store)));
        cx.spawn_in(window, async move |this, cx| {
            let projects = projects.await.map_err(|e| e.to_string());
            let appearance = appearance.await;
            this.update_in(cx, |this, window, cx| {
                let first = this.projects.is_none();
                this.projects = Some(keep_loaded(this.projects.take(), projects));
                // The saved screen inside a collapsed subtree is revealed once,
                // not again on every reload (that would undo a collapse).
                if let Some(id) = first
                    .then(|| route::project_id(&this.layout.screen))
                    .flatten()
                {
                    this.reveal_project(id);
                }
                // A failed read keeps the theme the app already has.
                if let Ok(Ok(a)) = appearance {
                    this.theme_setting = a.theme;
                    this.theme_custom = a.custom;
                    this.nav_mark = a.nav_mark;
                    this.mark_skin = a.mark_skin;
                }
                this.apply_theme(window, cx);
                // A saved route that was gone falls back to the dashboard, which
                // `new` could not load while the route still looked like a project.
                if this.dashboard_unstarted() {
                    this.load_dashboard(window, cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn apply_theme(&mut self, window: &Window, cx: &mut Context<Self>) {
        let system_dark = matches!(
            window.appearance(),
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        );
        // The theme editor's unsaved draft stands in for the active custom
        // theme it was opened on (prefs/appearance.rs).
        let preview = self
            .prefs
            .appearance()
            .preview()
            .filter(|p| self.theme_setting.as_deref() == Some(p.id.as_str()));
        let theme = theme::resolve(
            self.theme_setting.as_deref(),
            preview.or(self.theme_custom.as_ref()),
            system_dark,
        );
        if self.applied.as_ref() != Some(&theme) {
            theme::apply(cx, &theme);
            self.applied = Some(theme);
            self.plugins_theme_changed(cx);
            cx.notify();
        }
    }

    /// How many projects the data layer loaded; `None` while loading or
    /// after a failed load.
    pub fn project_count(&self) -> Option<usize> {
        self.projects.as_ref()?.as_ref().ok().map(Vec::len)
    }

    pub fn layout(&self) -> &Layout {
        &self.layout
    }

    pub fn dock(&self) -> &Entity<DockArea> {
        &self.dock
    }

    pub(crate) fn project_list(&self) -> &[Project] {
        match &self.projects {
            Some(Ok(projects)) => projects,
            _ => &[],
        }
    }

    /// The route the center shows: the saved screen, or the dashboard when
    /// that is a project that no longer exists. The saved screen itself is
    /// left alone, so a project that comes back is where the person left it.
    pub fn screen(&self) -> String {
        let loaded = self.projects.as_ref().and_then(|p| p.as_ref().ok());
        route::effective(&self.layout.screen, loaded.map(Vec::as_slice))
    }

    /// What the center's heading says.
    pub fn screen_title(&self) -> String {
        let screen = self.screen();
        match route::title(&screen, self.project_list()) {
            Some(title) => title,
            None if self.projects.is_none() => "Loading…".to_string(),
            // A project route while the list failed to load: not a raw route.
            None => route::GLOBALS[0].1.to_string(),
        }
    }

    /// The nav's rows, its cursor row and the open screen. A project's rows
    /// follow the tree (a parent, then its subtree) minus whatever a collapsed
    /// project hides; a folded "Projects" header leaves none.
    pub(crate) fn nav(&self) -> (Vec<NavRow>, String, String) {
        // A project's tabs all sit on the project's row.
        let screen = route::nav_route(&self.screen());
        let projects = self.project_list();
        let nodes = self.nav_nodes();
        let mut rows: Vec<NavRow> = route::GLOBALS
            .iter()
            .map(|(route, label)| NavRow {
                route: route.to_string(),
                label: label.to_string(),
                depth: 0,
                subtree: None,
            })
            .collect();
        if self.projects_open {
            let tree = nav_order::tree_rows(&nodes);
            for row in nav_order::visible_rows(tree, &nodes, &self.nav_pref.collapsed) {
                let Some(p) = projects.iter().find(|p| p.id == row.id) else {
                    continue;
                };
                rows.push(NavRow {
                    route: route::project_route(p.id),
                    label: p.name.clone(),
                    depth: row.depth,
                    subtree: nav_order::has_children(&nodes, p.id)
                        .then(|| self.nav_pref.collapsed.contains(&p.id)),
                });
            }
        }
        // A cursor on a row that is gone (an archived project, a collapsed
        // subtree) follows the screen.
        let cursor = self
            .cursor
            .as_deref()
            .map(route::nav_route)
            .filter(|c| rows.iter().any(|r| r.route == *c))
            .unwrap_or_else(|| screen.clone());
        (rows, cursor, screen)
    }

    /// Opens `route` in the center and remembers it for the next launch.
    pub(crate) fn open(&mut self, route: String, window: &Window, cx: &mut Context<Self>) {
        // `terminal` is a verb: it reveals the dock panel, the screen stays.
        if route == terminal::ROUTE {
            return cx.defer_in(window, |this, window, cx| this.reveal_terminal(window, cx));
        }
        let moved = self.layout.screen != route;
        if moved {
            self.layout.screen = route.clone();
            self.save();
        }
        if route != inbox::ROUTE {
            self.inbox.close();
            // Leaving the page silences it (the web unmounting its player).
            self.inbox.stop_speaking();
        }
        // A session stays open over its own dashboard, global or a project's.
        if moved || cc::scope_of(&route).is_none() {
            self.cc_session.close();
        }
        if let Some(id) = route::project_id(&route) {
            self.reveal_project(id);
            self.record_recent_project(id);
        }
        self.cursor = Some(route);
        self.leave_prefs_tab(cx);
        self.load_board(window, cx);
        self.load_inbox(window, cx);
        self.load_kb(window, cx);
        self.load_dashboard(window, cx);
        self.load_watcher(true, window, cx);
        self.load_ambient(cx);
        self.load_artifacts(window, cx);
        self.load_settings(window, cx);
        self.load_prefs(prefs::Source::Open, window, cx);
        self.load_library(window, cx);
        self.load_scripts(window, cx);
        self.load_workflows(window, cx);
        self.load_files(window, cx);
        self.load_git(window, cx);
        self.sync_terminal(window, cx);
        self.load_project_counts(window, cx);
        // Main is the screen's pane: a closed one comes back for any route.
        if !self.pane_shown(panes::Pane::Main) {
            cx.defer_in(window, |this, window, cx| {
                this.reveal_pane(panes::Pane::Main, window, cx)
            });
        }
        cx.notify();
    }

    pub(crate) fn nav_move(&mut self, by: isize, cx: &mut Context<Self>) {
        let (rows, cursor, _) = self.nav();
        let at = rows.iter().position(|r| r.route == cursor).unwrap_or(0);
        let to = at.saturating_add_signed(by).min(rows.len() - 1);
        self.cursor = Some(rows[to].route.clone());
        cx.notify();
    }

    pub(crate) fn nav_open(&mut self, window: &Window, cx: &mut Context<Self>) {
        let (_, cursor, _) = self.nav();
        self.open(cursor, window, cx);
    }

    /// The highlighted switcher row, kept inside a list that shrank.
    fn highlight(&self) -> usize {
        let last = self.switcher_rows().len().saturating_sub(1);
        self.switcher.as_ref().map_or(0, |s| s.highlight.min(last))
    }

    /// The switcher's rows: the projects matching what is typed.
    fn switcher_rows(&self) -> Vec<&Project> {
        match &self.switcher {
            Some(s) => route::matching(self.project_list(), &s.query),
            None => Vec::new(),
        }
    }

    fn toggle_switcher(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.switcher.is_some() {
            return self.close_switcher(window, cx);
        }
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Switch project…"));
        let typed = cx.subscribe(&input, |this, input, event: &InputEvent, cx| {
            if let (InputEvent::Change, Some(s)) = (event, this.switcher.as_mut()) {
                s.query = input.read(cx).value().to_string();
                s.highlight = 0;
                cx.notify();
            }
        });
        input.update(cx, |input, cx| input.focus(window, cx));
        self.switcher = Some(Switcher {
            input,
            query: String::new(),
            highlight: 0,
            _subs: vec![typed],
        });
        cx.notify();
    }

    fn close_switcher(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.switcher = None;
        self.focus_nav(window, cx);
        cx.notify();
    }

    fn switcher_move(&mut self, by: isize, cx: &mut Context<Self>) {
        let (at, rows) = (self.highlight(), self.switcher_rows().len());
        if let Some(s) = self.switcher.as_mut() {
            s.highlight = at.saturating_add_signed(by).min(rows.saturating_sub(1));
            cx.notify();
        }
    }

    /// Opens the project the switcher highlights, if any match.
    fn switcher_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let at = self.highlight();
        let Some(id) = self.switcher_rows().get(at).map(|p| p.id) else {
            return;
        };
        self.open(route::project_route(id), window, cx);
        self.close_switcher(window, cx);
    }

    /// The switcher as the web's command palette (`.command-palette*`,
    /// App.css:7480-7670), showing the one section it has: projects.
    fn render_switcher(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let switcher = self.switcher.as_ref()?;
        let highlight = self.highlight();
        let p = theme::palette(cx).clone();
        let query = switcher.query.to_lowercase();
        let tag = |text: &'static str, p: &theme::Palette| {
            div()
                .flex_none()
                .min_w(px(72.))
                .flex()
                .justify_end()
                .text_color(p.muted)
                .text_size(px(11.52))
                .font_weight(FontWeight::EXTRA_BOLD)
                .child(text)
        };
        let rows = self
            .switcher_rows()
            .into_iter()
            .enumerate()
            .map(|(at, project)| {
                let id = project.id;
                let active = at == highlight;
                let (wash, surface) = (p.cyan.opacity(0.08), p.surface);
                // `.command-palette-label mark`: the matched run in `--cyan`, heavy.
                let name = project.name.clone();
                let lower = name.to_lowercase();
                let label = match lower.find(&query) {
                    // Only where lowercasing kept every offset of `name`.
                    Some(start)
                        if !query.is_empty()
                            && lower.len() == name.len()
                            && name.is_char_boundary(start)
                            && name.is_char_boundary(start + query.len()) =>
                    {
                        let range = start..start + query.len();
                        let mark = HighlightStyle {
                            color: Some(p.cyan),
                            font_weight: Some(FontWeight::EXTRA_BOLD),
                            ..Default::default()
                        };
                        StyledText::new(name.clone()).with_highlights(vec![(range, mark)])
                    }
                    _ => StyledText::new(name.clone()),
                };
                tagged(format!("switcher-row-{id}"), name)
                    .min_h(px(38.4))
                    .px(px(9.6))
                    .py(px(6.4))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(tokens::SPACE_0_75)
                    .rounded(tokens::RADIUS_SM)
                    .text_size(px(16.8))
                    .text_color(p.text)
                    .when(active, |d| d.bg(wash).text_color(p.cyan))
                    .when(!active, |d| d.hover(move |s| s.bg(surface)))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open(route::project_route(id), window, cx);
                        this.close_switcher(window, cx);
                    }))
                    .child(div().flex_1().min_w(px(0.)).truncate().child(label))
                    .child(tag("PROJECT", &p))
            });
        let kbd = |key: &'static str, p: &theme::Palette| {
            div()
                .mr(px(5.6))
                .px(px(6.4))
                .rounded(px(6.))
                .border_1()
                .border_color(p.border)
                .bg(p.surface)
                .text_color(p.text)
                .font_family(tokens::FONT_MONO)
                .text_size(tokens::TEXT_XS)
                .child(key)
        };
        let hint = |key: &'static str, what: &'static str, p: &theme::Palette| {
            div().flex().items_center().child(kbd(key, p)).child(what)
        };
        let mut glow = BoxShadow::new(px(0.), px(0.), p.cyan.opacity(0.2));
        glow.blur_radius = px(32.);
        let height = window.viewport_size().height;
        // The input swallows up, down, enter and escape, so they are taken
        // here first, before it sees them.
        Some(
            div()
                .id("switcher")
                // Nothing under the backdrop sees the press, so closing it
                // never also clicks the nav row beneath.
                .occlude()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| this.close_switcher(window, cx)),
                )
                .absolute()
                .inset_0()
                .flex()
                .justify_center()
                .items_start()
                // `.command-palette-backdrop`: the page dimmed, the box 12vh down.
                .bg(p.bg.opacity(0.75))
                .pt(height * 0.12)
                .capture_action(cx.listener(|this, _: &MoveUp, _, cx| {
                    this.switcher_move(-1, cx);
                    cx.stop_propagation();
                }))
                .capture_action(cx.listener(|this, _: &MoveDown, _, cx| {
                    this.switcher_move(1, cx);
                    cx.stop_propagation();
                }))
                .capture_action(cx.listener(|this, _: &Enter, window, cx| {
                    this.switcher_open(window, cx);
                    cx.stop_propagation();
                }))
                .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                    this.close_switcher(window, cx);
                    cx.stop_propagation();
                }))
                .child(
                    div()
                        .debug_selector(|| "switcher-panel".to_string())
                        // A click inside is not a click on the backdrop.
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .w(px(640.))
                        .max_w(relative(0.9))
                        .max_h(height * 0.7)
                        .flex()
                        .flex_col()
                        .overflow_hidden()
                        .rounded(tokens::RADIUS_MD)
                        .border_1()
                        .border_color(p.border)
                        .bg(p.panel)
                        .shadow(vec![glow])
                        .child(
                            div().border_b_1().border_color(p.hairline).child(
                                Input::new(&switcher.input)
                                    .appearance(false)
                                    .text_size(px(18.4))
                                    .px(tokens::SPACE_1)
                                    .py(tokens::SPACE_0_75)
                                    .accessibility_id("switcher-input")
                                    .aria_label("Switch project"),
                            ),
                        )
                        .child(
                            div()
                                .id("switcher-rows")
                                .flex_1()
                                .min_h(px(0.))
                                .overflow_y_scroll()
                                .flex()
                                .flex_col()
                                .p(px(6.4))
                                .child(
                                    div()
                                        .pt(tokens::SPACE_0_5)
                                        .px(px(9.6))
                                        .pb(px(3.2))
                                        .text_color(p.muted)
                                        .text_size(px(11.52))
                                        .font_weight(FontWeight::EXTRA_BOLD)
                                        .child("PROJECTS"),
                                )
                                .children(rows),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap(tokens::SPACE_1)
                                .px(tokens::SPACE_1)
                                .py(tokens::SPACE_0_5)
                                .border_t_1()
                                .border_color(p.hairline)
                                .text_size(px(12.8))
                                .text_color(p.muted)
                                .child(hint("↑↓", "move", &p))
                                .child(hint("↵", "open", &p))
                                .child(hint("esc", "close", &p)),
                        ),
                ),
        )
    }

    /// The web's header band (`header`, App.css:5): the brand on the left,
    /// the "Go to ⌘K" hint (`.header-hint`, opens the switcher) on the right.
    fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = theme::palette(cx).clone();
        let mut glow = BoxShadow::new(px(0.), px(1.), p.cyan.opacity(0.15));
        glow.blur_radius = px(12.);
        // `.brand-mark`: seven bars, tallest in the middle, in the web's colours.
        let bars = [
            (8., 0x8a2bff),
            (22., 0xff2bd6),
            (36., 0x2b8aff),
            (48., 0x29e6ff),
            (36., 0x2b8aff),
            (22., 0xff2bd6),
            (8., 0x8a2bff),
        ];
        let mark = div()
            .size(px(20.8))
            .flex()
            .items_center()
            .justify_center()
            .gap(px(0.6))
            .children(bars.map(|(len, colour)| {
                div()
                    .w(px(2.))
                    .h(px(len * 20.8 / 64.))
                    .rounded(px(1.))
                    .bg(Hsla::from(rgb(colour)))
            }));
        // `.brand`: Orbitron 700 at 1.1rem in `--text-h`, uppercase, 0.35em
        // apart (GPUI has no letter-spacing, so each letter is its own box).
        let word = div()
            .flex()
            .gap(px(17.6 * 0.35))
            .font_family(tokens::FONT_BRAND)
            .font_weight(FontWeight::BOLD)
            .text_size(px(17.6))
            .text_color(p.text_h)
            .children(["N", "A", "R", "U"].map(|l| div().child(l)));
        let brand = tagged("shell-brand".to_string(), "Naru")
            .role(Role::Label)
            .flex()
            .items_center()
            .gap(tokens::SPACE_0_5)
            .child(mark)
            .child(self.brand_text(word, cx));
        let (muted, cyan) = (p.muted, p.cyan);
        // The web's palette command "Hide sidebar" / "Show sidebar", as a
        // header control (the web has no button for it).
        let shown = !self.nav_closed(cx);
        let label = if shown {
            "Hide sidebar"
        } else {
            "Show sidebar"
        };
        let toggle = tagged("nav-toggle".to_string(), label)
            .flex()
            .items_center()
            .min_h(px(35.2))
            .px(px(11.2))
            .border(px(1.5))
            .border_color(p.border)
            .rounded(px(10.))
            .bg(p.bg)
            .text_color(muted)
            .text_size(tokens::TEXT_CONTROL)
            .font_weight(FontWeight::SEMIBOLD)
            .hover(move |s| s.text_color(cyan))
            .on_click(cx.listener(|this, _, window, cx| this.toggle_nav(window, cx)))
            .child(if shown { "◧" } else { "▣" });
        let hint = tagged("shell-hint".to_string(), "Go to")
            .flex()
            .items_center()
            .gap(tokens::SPACE_0_5)
            .min_h(px(35.2))
            .px(px(11.2))
            .border(px(1.5))
            .border_color(p.border)
            .rounded(px(10.))
            .bg(p.bg)
            .text_color(muted)
            .text_size(tokens::TEXT_CONTROL)
            .font_weight(FontWeight::SEMIBOLD)
            .hover(move |s| s.text_color(cyan))
            .on_click(cx.listener(|this, _, window, cx| this.toggle_switcher(window, cx)))
            .child("Go to")
            .child(
                div()
                    .px(px(6.4))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(p.border)
                    .bg(p.surface)
                    .text_color(p.text)
                    .font_family(tokens::FONT_MONO)
                    .text_size(tokens::TEXT_XS)
                    .child("⌘K"),
            );
        div()
            .id("shell-header")
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .gap(tokens::SPACE_1)
            .px(tokens::SPACE_1_5)
            .py(px(9.6))
            .border_b_1()
            .border_color(p.border_bright)
            .shadow(vec![glow])
            .bg(p.bg.opacity(0.85))
            .child(
                // `.header-left`'s `min-width: 0`: it gives way (a long
                // project name clips) before the right cluster leaves the
                // window.
                div()
                    .flex()
                    .items_center()
                    .gap(tokens::SPACE_1)
                    .min_w_0()
                    .overflow_hidden()
                    // A nav moved out of the left dock has nothing to toggle.
                    .when(self.dock.read(cx).has_dock(DockPlacement::Left), |d| {
                        d.child(toggle)
                    })
                    .child(brand)
                    .child(self.render_project_switcher(cx)),
            )
            .child(self.render_layout_bar(cx))
            .child(
                // `.header-right`'s `flex: none`.
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(tokens::SPACE_0_5)
                    .child(self.render_header_inbox(cx))
                    .child(hint)
                    .child(self.render_header_live(cx))
                    .children(self.render_header_usage(cx))
                    .children(self.render_dock_toggle(DockPlacement::Bottom, cx))
                    .children(self.render_dock_toggle(DockPlacement::Right, cx)),
            )
    }

    /// The right (or bottom) dock's show / hide button at the header's right
    /// end, drawn as `nav-toggle` is (task 3013). Only while that dock exists,
    /// as the tab-bar toggle it replaces.
    fn render_dock_toggle(
        &self,
        at: DockPlacement,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let dock = self.dock.read(cx);
        if !dock.has_dock(at) {
            return None;
        }
        let shown = dock.is_dock_open(at);
        let (id, label, glyph) = match (at, shown) {
            (DockPlacement::Bottom, true) => ("dock-toggle-bottom", "Hide bottom panel", "⬓"),
            (DockPlacement::Bottom, false) => ("dock-toggle-bottom", "Show bottom panel", "▣"),
            (_, true) => ("dock-toggle-right", "Hide right panel", "◨"),
            (_, false) => ("dock-toggle-right", "Show right panel", "▣"),
        };
        let p = theme::palette(cx).clone();
        let cyan = p.cyan;
        Some(
            tagged(id.to_string(), label)
                .flex()
                .items_center()
                .min_h(px(35.2))
                .px(px(11.2))
                .border(px(1.5))
                .border_color(p.border)
                .rounded(px(10.))
                .bg(p.bg)
                .text_color(p.muted)
                .text_size(tokens::TEXT_CONTROL)
                .font_weight(FontWeight::SEMIBOLD)
                .hover(move |s| s.text_color(cyan))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.dock.update(cx, |d, cx| d.toggle_dock(at, window, cx));
                    cx.notify();
                }))
                .child(glyph),
        )
    }
}

impl Render for Main {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_whiteboard(window, cx);
        self.sync_artifacts(window, cx);
        self.sync_files_web(window, cx);
        self.sync_plugin_panes(window, cx);
        let theme = cx.theme();
        let fg = theme.foreground;
        let bg = theme::palette(cx).bg;
        let switcher = self.render_switcher(window, cx);
        let panels_menu = self.render_panels_menu(cx);
        let menu_backdrop = self.render_menu_backdrop(cx);
        let layout_menu = self.render_layout_menu(cx);
        let header = self.render_header(cx);
        let closed = self.nav_closed(cx);
        div()
            .id("shell")
            .key_context("Shell")
            .on_key_down(cx.listener(Self::header_key))
            .when(closed, |d| d.track_focus(&self.shell_focus))
            .on_action(
                cx.listener(|this, _: &OpenSwitcher, window, cx| this.toggle_switcher(window, cx)),
            )
            .relative()
            .size_full()
            .bg(bg)
            .text_color(fg)
            .child(theme::grid_backdrop(cx))
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .flex_col()
                    .child(header)
                    .child(div().flex_1().min_h(px(0.)).child(self.dock.clone())),
            )
            .children(menu_backdrop)
            .children(panels_menu)
            .children(layout_menu)
            .children(switcher)
    }
}

/// The project list after a reload: a failed read keeps the list already
/// loaded (and says so), and is kept itself only when nothing loaded yet.
fn keep_loaded(
    previous: Option<Result<Vec<Project>, String>>,
    reloaded: Result<Vec<Project>, String>,
) -> Result<Vec<Project>, String> {
    match (reloaded, previous) {
        (Err(e), Some(Ok(good))) => {
            eprintln!("naru-desktop: project reload failed: {e}");
            Ok(good)
        }
        (reloaded, _) => reloaded,
    }
}

/// The saved dock state, if the layout has one this build can use: it parses,
/// is of this version, and still holds the nav. Any other panel may be closed
/// (the web lets Main close too), so none is required.
fn saved_dock(layout: &Layout) -> Option<DockAreaState> {
    dock_from_value(layout.panels.get(DOCK_KEY)?)
}

/// A dumped dock a layout holds, if this build can use it (`saved_dock`).
pub(crate) fn dock_from_value(value: &serde_json::Value) -> Option<DockAreaState> {
    fn holds(state: &PanelState, name: &str) -> bool {
        state.panel_name == name || state.children.iter().any(|c| holds(c, name))
    }
    let state: DockAreaState = serde_json::from_value(value.clone()).ok()?;
    let roots: Vec<&PanelState> = std::iter::once(&state.center)
        .chain(
            [&state.left_dock, &state.right_dock, &state.bottom_dock]
                .into_iter()
                .flatten()
                .map(|d| d.panel()),
        )
        .collect();
    let whole = roots.iter().any(|root| holds(root, NAV));
    (state.version == Some(DOCK_VERSION) && whole).then_some(state)
}

/// The dock the person left, or the default one: the nav on the left, the
/// screen in the center. `hidden` is the nav's saved flag: it, not the dock's
/// own open state, decides whether the nav starts closed.
fn build_dock(
    layout: &Layout,
    hidden: bool,
    preset: &str,
    window: &mut Window,
    cx: &mut Context<Main>,
) -> Entity<DockArea> {
    let (dock, skin) = DockSkin::dock_area("naru", Some(DOCK_VERSION), window, cx);
    // The web's dock: every pane has its tab bar, and a tab closes with its X.
    skin.set_panel_style(PanelStyle::TabBar, cx);
    skin.set_close_button_visible(true, cx);
    // The docks open and close from the shell header (`nav-toggle`,
    // `dock-toggle-right`, `dock-toggle-bottom`, task 3013), not from a pane's
    // tab bar. gpui-component hides its tab-bar toggles only all together.
    skin.set_toggle_button_visible(false, cx);
    let loaded = saved_dock(layout)
        .is_some_and(|state| dock.update(cx, |d, cx| d.load(state, window, cx)).is_ok());
    if loaded {
        // A dock saved closed would hide the nav for good (the header's
        // toggle only brings back what `hidden` says was hidden on purpose).
        dock.update(cx, |d, cx| {
            for at in [
                DockPlacement::Left,
                DockPlacement::Right,
                DockPlacement::Bottom,
            ] {
                if d.has_dock(at) && !d.is_dock_open(at) {
                    d.toggle_dock(at, window, cx);
                }
            }
        });
    }
    if !loaded {
        let nav = panel_handle(cx.new(NavPanel::new));
        // The center's room: the window less the nav and the header band.
        let view = window.viewport_size();
        let area = size(
            (view.width - px(NAV_WIDTH)).max(px(300.)),
            (view.height - px(52.)).max(px(300.)),
        );
        let center = panes::preset_center(preset, area, cx);
        dock.update(cx, |d, cx| {
            d.add_panel_view(nav, DockPlacement::Left, Some(px(NAV_WIDTH)), window, cx);
            d.set_center(center, window, cx);
        });
    }
    if hidden {
        dock.update(cx, |d, cx| {
            if d.is_dock_open(DockPlacement::Left) {
                d.toggle_dock(DockPlacement::Left, window, cx);
            }
        });
    }
    dock
}

/// Opens the main window where the saved layout left it (centered the first
/// time). `gpui_component::init` must have run on `cx`.
pub fn open_main(
    cx: &mut App,
    (data, changes): (Data, Changes),
    layout_path: PathBuf,
) -> gpui::Result<(WindowHandle<Root>, Entity<Main>)> {
    init(cx);
    let layout = Layout::load(&layout_path);
    // The saved rect, unless it is degenerate or on a display that is gone.
    let bounds = layout
        .window
        .map(|r| Bounds::new(point(px(r.x), px(r.y)), size(px(r.w), px(r.h))))
        .filter(|b| {
            b.size.width >= px(MIN_WINDOW)
                && b.size.height >= px(MIN_WINDOW)
                && cx.displays().iter().any(|d| d.bounds().intersects(b))
        })
        .unwrap_or_else(|| Bounds::centered(None, size(px(1000.), px(680.)), cx));
    let options = WindowOptions {
        titlebar: Some(gpui::TitlebarOptions {
            title: Some(TITLE.into()),
            ..Default::default()
        }),
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        ..Default::default()
    };
    let mut main = None;
    let window = cx.open_window(options, |window, cx| {
        let view = cx.new(|cx| Main::new(data, changes, layout, layout_path, window, cx));
        main = Some(view.clone());
        cx.new(|cx| Root::new(view, window, cx))
    })?;
    Ok((window, main.expect("the window built its view")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_reload_keeps_the_list_already_loaded() {
        let list = || Ok(Vec::new());
        let err = || Err("boom".to_string());
        assert_eq!(keep_loaded(Some(list()), err()), list());
        assert_eq!(keep_loaded(None, err()), err());
        assert_eq!(keep_loaded(Some(err()), err()), err());
        assert_eq!(keep_loaded(Some(err()), list()), list());
    }
}
