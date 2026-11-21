//! The web's tiled, tabbed panes in the native dock (task 2977): the seven
//! panel ids of `frontend/src/dockLayout.ts` the app has (`main`, `chat`,
//! `board`, `agents`, `terminal`, `watcher`, `projects`), the default `talk`
//! layout, the shell header's `⋯` menu that reopens a closed one, and the
//! generic "reveal" every panel shares: when the dock holds the panel it is
//! selected (and its dock opened), otherwise a new one is added to the right
//! dock, as the web's root-right.
//!
//! Closed is simply absent from the dock: the saved dock (`store_dock`) lists
//! what is open, so a closed panel stays closed across a relaunch.

use crate::nav_order;
use crate::panels::{ScreenPanel, Shell, dock_tab, dock_tab_style, tagged};
use crate::theme::{self, tokens};
use crate::{Main, live, route, terminal, watcher};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AnyWeakEntity, App, AppContext as _, BoxShadow, Context, Div, EventEmitter,
    FocusHandle, Focusable, Global, InteractiveElement, IntoElement, MouseButton, ParentElement,
    Render, Role, Stateful, StatefulInteractiveElement, Styled, WeakEntity, Window, div, px,
};
use gpui_component::dock::{
    BasePanel, BasePanelView, DockArea, DockAreaState, DockLayout, DockPlacement, Panel,
    PanelEvent, PanelId, PanelState, TitleStyle, panel_handle, register_panel,
};
use naru::core::ProjectCounts;
use std::collections::HashSet;
use std::sync::Arc;

/// One of the web's dock panels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pane {
    Main,
    Chat,
    Board,
    Agents,
    Terminal,
    Watcher,
    Projects,
}

impl Pane {
    /// The `⋯` menu's order (`PANEL_IDS` in `dockLayout.ts`, minus the panels
    /// the app does not have).
    pub const ALL: [Pane; 7] = [
        Pane::Main,
        Pane::Chat,
        Pane::Board,
        Pane::Agents,
        Pane::Terminal,
        Pane::Watcher,
        Pane::Projects,
    ];

    /// The web's panel id; the menu item and the panel's body carry it.
    pub fn id(self) -> &'static str {
        match self {
            Pane::Main => "main",
            Pane::Chat => "chat",
            Pane::Board => "board",
            Pane::Agents => "agents",
            Pane::Terminal => "terminal",
            Pane::Watcher => "watcher",
            Pane::Projects => "projects",
        }
    }

    /// The web's tab label (`LABELS`).
    pub fn label(self) -> &'static str {
        match self {
            Pane::Main => "Main",
            Pane::Chat => "Chat",
            Pane::Board => "Whiteboard",
            Pane::Agents => "Agents",
            Pane::Terminal => "Terminal",
            Pane::Watcher => "Agent watcher",
            Pane::Projects => "Projects",
        }
    }

    /// The name the panel is registered under in a saved dock. `ScreenPanel`
    /// and `TerminalPanel` are the names earlier builds saved.
    pub fn panel_name(self) -> &'static str {
        match self {
            Pane::Main => crate::panels::SCREEN,
            Pane::Chat => "ChatPanel",
            Pane::Board => "WhiteboardPanel",
            Pane::Agents => "AgentsPanel",
            Pane::Terminal => terminal::dock::PANEL,
            Pane::Watcher => "WatcherPanel",
            Pane::Projects => "ProjectsPanel",
        }
    }

    /// How wide a panel revealed into the right dock starts.
    fn width(self) -> f32 {
        match self {
            Pane::Main => 640.,
            Pane::Terminal => terminal::dock::WIDTH,
            _ => 420.,
        }
    }
}

/// The panel the dock built last for each pane (new or restored), so a reveal
/// can select it.
#[derive(Default)]
struct Slots(Vec<(Pane, AnyWeakEntity)>);

impl Global for Slots {}

/// Records `panel` as the dock's current one for `pane`.
pub(crate) fn remember<T: 'static>(pane: Pane, panel: WeakEntity<T>, cx: &mut App) {
    let slots = cx.default_global::<Slots>();
    slots.0.retain(|(p, _)| *p != pane);
    slots.0.push((pane, panel.into()));
}

fn slot(pane: Pane, cx: &App) -> Option<PanelId> {
    let slots = cx.try_global::<Slots>()?;
    let (_, weak) = slots.0.iter().find(|(p, _)| *p == pane)?;
    weak.upgrade().map(|e| PanelId::from(e.entity_id()))
}

/// The dock's panel for Chat, Whiteboard, Agents, Agent watcher or Projects,
/// if it holds one (the headless tests close it as its tab's X does).
pub fn pane_panel(pane: Pane, cx: &App) -> Option<gpui::Entity<PanePanel>> {
    let slots = cx.try_global::<Slots>()?;
    let (_, weak) = slots.0.iter().find(|(p, _)| *p == pane)?;
    weak.upgrade()?.downcast::<PanePanel>().ok()
}

/// Registers the panels a saved dock rebuilds by name.
pub(crate) fn register(cx: &mut App) {
    for pane in [
        Pane::Chat,
        Pane::Board,
        Pane::Agents,
        Pane::Watcher,
        Pane::Projects,
    ] {
        register_panel(cx, pane.panel_name(), move |_, _, cx| {
            panel_handle(cx.new(|cx| PanePanel::new(pane, cx)))
        });
    }
}

fn collect_names(state: &PanelState, out: &mut HashSet<String>) {
    out.insert(state.panel_name.clone());
    for child in &state.children {
        collect_names(child, out);
    }
}

/// Every panel name a dumped dock holds, nested ones included.
pub(crate) fn panel_names(state: &DockAreaState) -> HashSet<String> {
    let walk = collect_names;
    let mut names = HashSet::new();
    walk(&state.center, &mut names);
    for dock in [&state.left_dock, &state.right_dock, &state.bottom_dock]
        .into_iter()
        .flatten()
    {
        walk(dock.panel(), &mut names);
    }
    names
}

/// A new panel for `pane`, as the dock holds it.
fn make(pane: Pane, cx: &mut App) -> Arc<dyn BasePanelView> {
    match pane {
        Pane::Main => panel_handle(cx.new(ScreenPanel::new)),
        Pane::Terminal => panel_handle(cx.new(terminal::dock::TerminalPanel::new)),
        _ => panel_handle(cx.new(|cx| PanePanel::new(pane, cx))),
    }
}

/// The web's `talk` preset (`dockLayout.ts`): Main over a tab group of
/// Agents and Terminal in the first column (3), then Whiteboard (1.6) and
/// Chat (1.4). Sized from `area`, the center's room.
pub(crate) fn default_center(area: gpui::Size<gpui::Pixels>, cx: &mut App) -> DockLayout {
    let main = make(Pane::Main, cx);
    let agents = make(Pane::Agents, cx);
    let term = make(Pane::Terminal, cx);
    let board = make(Pane::Board, cx);
    let chat = make(Pane::Chat, cx);
    // Slot sizes start as pixels (only a measured re-layout turns them into
    // shares), so they are the ratios of the area the center will get.
    let (w, h) = (area.width, area.height);
    DockLayout::h_split()
        .child(
            DockLayout::v_split()
                .child(DockLayout::tabs().panel_view(main, cx), Some(h * (2. / 3.)))
                .child(
                    DockLayout::tabs()
                        .panel_view(agents, cx)
                        .panel_view(term, cx)
                        .active_index(0),
                    Some(h * (1. / 3.)),
                ),
            Some(w * (3. / 6.)),
        )
        .child(
            DockLayout::tabs().panel_view(board, cx),
            Some(w * (1.6 / 6.)),
        )
        .child(
            DockLayout::tabs().panel_view(chat, cx),
            Some(w * (1.4 / 6.)),
        )
}

/// The dock panel for Chat, Whiteboard, Agents, Agent watcher and Projects:
/// it only draws what `Main` holds.
pub struct PanePanel {
    pane: Pane,
    main: WeakEntity<Main>,
    focus: FocusHandle,
    /// Whether this is its group's shown tab (`Panel::set_active`).
    active: bool,
}

impl PanePanel {
    pub fn new(pane: Pane, cx: &mut Context<Self>) -> Self {
        let main = cx.global::<Shell>().main.clone();
        if let Some(main) = main.upgrade() {
            cx.observe(&main, |_, _, cx| cx.notify()).detach();
        }
        remember(pane, cx.weak_entity(), cx);
        PanePanel {
            pane,
            main,
            focus: cx.focus_handle(),
            active: false,
        }
    }
}

impl BasePanel for PanePanel {
    fn panel_name(&self) -> &'static str {
        self.pane.panel_name()
    }
    fn zoomable(&self, _: &App) -> bool {
        false
    }
    fn set_active(&mut self, active: bool, _: &mut Window, cx: &mut Context<Self>) {
        self.active = active;
        cx.notify();
        // Main learns it a tick later: the dock may be mid-update on Main.
        let (main, pane) = (self.main.clone(), self.pane);
        cx.spawn(async move |_, cx| {
            main.update(cx, |m, cx| m.set_pane_active(pane, active, cx))
                .ok();
        })
        .detach();
    }
}

impl Panel for PanePanel {
    fn title(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        dock_tab(self.pane.label(), self.active, cx)
    }
    fn title_style(&self, cx: &App) -> Option<TitleStyle> {
        dock_tab_style(cx)
    }
}

impl EventEmitter<PanelEvent> for PanePanel {}

impl Focusable for PanePanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// A panel's body: tagged `dock-panel-<id>` so loki and the tests find it.
pub(crate) fn body(pane: Pane) -> Stateful<Div> {
    tagged(format!("dock-panel-{}", pane.id()), pane.label())
        .role(Role::Group)
        .size_full()
        .p_2()
        .flex()
        .flex_col()
}

impl Render for PanePanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = self.main.upgrade().map(|main| {
            let state = main.read(cx);
            match self.pane {
                Pane::Chat => live::chat_view(&self.main, state, cx),
                Pane::Board => live::board_view(&self.main, state, cx),
                Pane::Agents => watcher::agents_view(&self.main, state, cx),
                Pane::Watcher => watcher::view(&self.main, state, cx),
                _ => projects_view(&self.main, state, cx),
            }
        });
        // The Whiteboard's native web view fills the panel itself.
        body(self.pane).children(content)
    }
}

/// The Projects panel: the nav's project tree with Back / Queue / Run / Done
/// per project (`ProjectsPanel.tsx`; pins, recents, the filter, the archived
/// switch and the keyboard are not ported).
fn projects_view(main: &WeakEntity<Main>, state: &Main, cx: &App) -> AnyElement {
    const CELL: f32 = 40.;
    let p = theme::palette(cx).clone();
    let nodes = state.nav_nodes();
    let projects = state.project_list();
    let current = route::project_id(&state.screen());
    let tree = nav_order::tree_rows(&nodes);
    let cell = |text: String, colour| {
        div()
            .w(px(CELL))
            .flex_none()
            .flex()
            .justify_end()
            .text_color(colour)
            .child(text)
    };
    let legend = div()
        .flex()
        .items_center()
        .pb(tokens::SPACE_0_25)
        .text_size(tokens::TEXT_XS)
        .child(div().flex_1())
        .child(cell("Back".into(), p.muted))
        .child(cell("Queue".into(), p.muted))
        .child(cell("Run".into(), p.muted))
        .child(cell("Done".into(), p.muted));
    let rows = nav_order::visible_rows(tree, &nodes, &state.nav_pref.collapsed)
        .into_iter()
        .filter_map(|row| {
            let project = projects.iter().find(|p| p.id == row.id)?;
            let id = project.id;
            let counts = state
                .project_counts
                .as_ref()
                .and_then(|all| all.iter().find(|c| c.project_id == id));
            let n = |pick: fn(&ProjectCounts) -> i64| match counts {
                Some(c) => pick(c).to_string(),
                None => String::new(),
            };
            let label = match counts {
                Some(c) => format!(
                    "{}: {} backlog, {} queued, {} running, {} done",
                    project.name, c.backlog, c.todo, c.in_progress, c.done
                ),
                None => project.name.clone(),
            };
            let collapsed = state.nav_pref.collapsed.contains(&id);
            let caret = if nav_order::has_children(&nodes, id) {
                let toggle = main.clone();
                let cyan = p.cyan;
                tagged(
                    format!("projects-collapse-{id}"),
                    format!(
                        "{} {}'s subprojects",
                        if collapsed { "Expand" } else { "Collapse" },
                        project.name
                    ),
                )
                .w(px(14.))
                .flex_none()
                .text_color(p.muted)
                .hover(move |s| s.text_color(cyan))
                .on_click(move |_, _, cx| {
                    toggle.update(cx, |m, cx| m.toggle_subtree(id, cx)).ok();
                })
                .child(if collapsed { "▸" } else { "▾" })
                .into_any_element()
            } else {
                div().w(px(14.)).flex_none().into_any_element()
            };
            let open = main.clone();
            let (surface, cyan) = (p.surface, p.cyan);
            let on = current == Some(id);
            Some(
                div()
                    .flex()
                    .items_center()
                    .pl(px(12. * row.depth as f32))
                    .child(caret)
                    .child(
                        tagged(format!("projects-row-{id}"), label)
                            .flex_1()
                            .min_w(px(0.))
                            .flex()
                            .items_center()
                            .px(tokens::SPACE_0_5)
                            .py(tokens::SPACE_0_25)
                            .border_l_2()
                            .border_color(if on {
                                p.cyan
                            } else {
                                gpui::Hsla::transparent_black()
                            })
                            .text_size(tokens::TEXT_SM)
                            .text_color(p.text)
                            .when(on, |d| d.bg(p.cyan.opacity(0.06)))
                            .hover(move |s| s.bg(surface).text_color(cyan))
                            .on_click(move |_, window, cx| {
                                let to = route::project_route(id);
                                open.update(cx, |m, cx| m.open(to, window, cx)).ok();
                            })
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .truncate()
                                    .child(project.name.clone()),
                            )
                            .child(cell(n(|c| c.backlog), p.muted))
                            .child(cell(n(|c| c.todo), p.text))
                            .child(cell(n(|c| c.in_progress), p.cyan))
                            .child(cell(n(|c| c.done), p.muted)),
                    )
                    .into_any_element(),
            )
        });
    div()
        .id("projects-rows")
        .size_full()
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .child(legend)
        .children(rows)
        .when(projects.is_empty(), |d| {
            d.child(div().text_color(p.muted).child("No projects"))
        })
        .into_any_element()
}

impl Main {
    /// Whether the dock held `pane` when it last changed (a click inside a
    /// panel runs where a dump cannot read the dock).
    pub fn pane_shown(&self, pane: Pane) -> bool {
        self.docked.contains(pane.panel_name())
    }

    /// The Projects panel's counts: `(backlog, todo, in_progress, done)` of a
    /// project, once loaded.
    pub fn project_counts_of(&self, project: i64) -> Option<(i64, i64, i64, i64)> {
        let all = self.project_counts.as_ref()?;
        let c = all.iter().find(|c| c.project_id == project)?;
        Some((c.backlog, c.todo, c.in_progress, c.done))
    }

    /// Whether the shell header's `⋯` menu is open.
    pub fn panels_menu_open(&self) -> bool {
        self.panels_menu
    }

    /// Reads the dock again for what it holds; called whenever it changed.
    pub(crate) fn sync_docked(&mut self, state: &DockAreaState) {
        self.docked = panel_names(state);
        // What sits in a closed dock is not on screen.
        self.hidden_panels = [&state.left_dock, &state.right_dock, &state.bottom_dock]
            .into_iter()
            .flatten()
            .filter(|d| !d.open())
            .flat_map(|d| {
                let mut one = HashSet::new();
                collect_names(d.panel(), &mut one);
                one
            })
            .collect();
        // A panel that left the dock is no longer its group's shown tab.
        let docked = &self.docked;
        self.active_panels.retain(|n| docked.contains(*n));
    }

    /// Whether `pane` is on screen: in the dock, the shown tab of its group,
    /// in a dock that is open. Unlike a per-frame paint flag this holds across
    /// redraws the (cached) panel takes no part in.
    pub fn pane_visible(&self, pane: Pane) -> bool {
        let name = pane.panel_name();
        self.docked.contains(name)
            && !self.hidden_panels.contains(name)
            && self.active_panels.contains(name)
    }

    /// `Panel::set_active` of a pane's panel.
    pub(crate) fn set_pane_active(&mut self, pane: Pane, active: bool, cx: &mut Context<Self>) {
        let changed = if active {
            self.active_panels.insert(pane.panel_name())
        } else {
            self.active_panels.remove(pane.panel_name())
        };
        if changed {
            cx.notify();
        }
    }

    /// Adds `panel` to the right dock, or selects it where the dock holds it
    /// (`existing`), and opens the dock it sits in.
    pub(crate) fn reveal_in_dock(
        &mut self,
        existing: Option<PanelId>,
        make: impl FnOnce(&mut Context<DockArea>) -> Arc<dyn BasePanelView>,
        width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let dock = self.dock.clone();
        dock.update(cx, |d, cx| {
            // The dock the panel sits in (the person may have moved it); the
            // center has no dock to open.
            let at = match existing {
                Some(id) => {
                    let at = [
                        DockPlacement::Left,
                        DockPlacement::Right,
                        DockPlacement::Bottom,
                    ]
                    .into_iter()
                    .find(|p| d.layout(*p).is_some_and(|t| t.contains_panel(id)));
                    d.select_panel(id, window, cx);
                    at
                }
                None => {
                    let panel = make(cx);
                    d.add_panel_view(panel, DockPlacement::Right, Some(px(width)), window, cx);
                    Some(DockPlacement::Right)
                }
            };
            if let Some(at) = at
                && d.has_dock(at)
                && !d.is_dock_open(at)
            {
                d.toggle_dock(at, window, cx);
            }
        });
    }

    /// Brings `pane` forward: selected where it is, else added to the right
    /// of the center. The routed screen and the nav highlight stay put.
    pub(crate) fn reveal_pane(&mut self, pane: Pane, window: &mut Window, cx: &mut Context<Self>) {
        if pane == Pane::Terminal {
            return self.reveal_terminal(window, cx);
        }
        let existing = slot(pane, cx).filter(|_| self.pane_shown(pane));
        self.reveal_in_dock(existing, |cx| make(pane, cx), pane.width(), window, cx);
        // The dock's `LayoutChanged` arrives after this update: say so now, or
        // the loaders below see it closed and a second reveal adds a twin.
        self.docked.insert(pane.panel_name().to_string());
        match pane {
            Pane::Watcher | Pane::Agents => self.load_watcher(true, window, cx),
            Pane::Projects => self.load_project_counts(window, cx),
            _ => {}
        }
        cx.notify();
    }

    /// Reads every project's four counts (`Store::project_counts`) on the
    /// data thread.
    pub(crate) fn load_project_counts(&mut self, window: &Window, cx: &mut Context<Self>) {
        if !self.pane_shown(Pane::Projects) {
            return;
        }
        let counts = self.data.call(|store| store.project_counts());
        cx.spawn_in(window, async move |this, cx| {
            let counts = counts.await;
            this.update(cx, |this, cx| {
                if let Ok(counts) = counts {
                    this.project_counts = Some(counts);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn toggle_panels_menu(&mut self, cx: &mut Context<Self>) {
        self.panels_menu = !self.panels_menu;
        cx.notify();
    }

    /// The `⋯` button of the shell header.
    pub(crate) fn render_panels_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = theme::palette(cx).clone();
        let (muted, cyan) = (p.muted, p.cyan);
        tagged("panels-menu".to_string(), "Panels")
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
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .hover(move |s| s.text_color(cyan))
            .on_click(cx.listener(|this, _, _, cx| this.toggle_panels_menu(cx)))
            .child("⋯")
    }

    /// The `⋯` menu: every pane, marked open or closed; choosing one reveals
    /// it (the web's reopen menu).
    pub(crate) fn render_panels_menu(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        if !self.panels_menu {
            return None;
        }
        let p = theme::palette(cx).clone();
        let mut glow = BoxShadow::new(px(0.), px(0.), p.cyan.opacity(0.2));
        glow.blur_radius = px(24.);
        let (surface, cyan) = (p.surface, p.cyan);
        let items = Pane::ALL.map(|pane| {
            let open = self.pane_shown(pane);
            let label = format!(
                "{} ({})",
                pane.label(),
                if open { "open" } else { "closed" }
            );
            tagged(format!("panels-menu-{}", pane.id()), label)
                .flex()
                .items_center()
                .gap(tokens::SPACE_0_5)
                .px(px(9.6))
                .py(px(6.4))
                .rounded(tokens::RADIUS_SM)
                .text_size(tokens::TEXT_CONTROL)
                .text_color(if open { p.text } else { p.muted })
                .hover(move |s| s.bg(surface).text_color(cyan))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.panels_menu = false;
                    this.reveal_pane(pane, window, cx);
                    cx.notify();
                }))
                .child(
                    div()
                        .w(px(14.))
                        .text_color(p.cyan)
                        .child(if open { "✓" } else { "" }),
                )
                .child(pane.label())
        });
        Some(
            div()
                .id("panels-menu-backdrop")
                .occlude()
                .absolute()
                .inset_0()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.panels_menu = false;
                        cx.notify();
                    }),
                )
                .child(
                    div()
                        .debug_selector(|| "panels-menu-list".to_string())
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .absolute()
                        .top(px(52.))
                        .right(px(12.))
                        .min_w(px(200.))
                        .flex()
                        .flex_col()
                        .p(px(6.4))
                        .rounded(tokens::RADIUS_MD)
                        .border_1()
                        .border_color(p.border)
                        .bg(p.panel)
                        .shadow(vec![glow])
                        .children(items),
                ),
        )
    }
}
