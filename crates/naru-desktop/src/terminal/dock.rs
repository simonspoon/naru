//! The docked terminal panel (task 2968): the web's `terminal` dock panel
//! (`docs/dock.md`), the global Terminal beside the routed page. `terminal` is
//! a verb, not a screen: `Main::open("terminal")` reveals this panel (added to
//! the right dock when no dock holds it, the dock opened, the panel selected)
//! and leaves the center screen and the nav highlight where they were. The
//! Global scope's shells belong to `Main`, so closing the panel ends none of
//! them and reopening it shows the same ones.

use super::{Entry, Scope, render_scope};
use crate::panels::{dock_tab, dock_tab_style};
use crate::{Main, Shell};
use gpui::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable, Global,
    IntoElement, ParentElement, Render, Styled, WeakEntity, Window, div, px,
};
use gpui_component::dock::{
    BasePanel, DockAreaState, DockPlacement, Panel, PanelEvent, PanelId, PanelState, TitleStyle,
    panel_handle,
};
use naru::core::config::workspace_dir;

/// The panel's registered name in a saved dock.
pub const PANEL: &str = "TerminalPanel";

/// Where a revealed panel's right dock starts, in pixels.
pub const WIDTH: f32 = 520.;

/// The panel the dock built last (new or restored), so a reveal can select it.
struct Slot(WeakEntity<TerminalPanel>);

impl Global for Slot {}

pub struct TerminalPanel {
    main: WeakEntity<Main>,
    focus: FocusHandle,
}

impl TerminalPanel {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let main = cx.global::<Shell>().main.clone();
        if let Some(main) = main.upgrade() {
            cx.observe(&main, |_, _, cx| cx.notify()).detach();
        }
        let this = cx.weak_entity();
        cx.set_global(Slot(this));
        TerminalPanel {
            main,
            focus: cx.focus_handle(),
        }
    }
}

impl BasePanel for TerminalPanel {
    fn panel_name(&self) -> &'static str {
        PANEL
    }
    fn zoomable(&self, _: &App) -> bool {
        false
    }
}

impl Panel for TerminalPanel {
    fn title(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        dock_tab("Terminal", cx)
    }
    fn title_style(&self, cx: &App) -> Option<TitleStyle> {
        dock_tab_style(cx)
    }
}

impl EventEmitter<PanelEvent> for TerminalPanel {}

impl Focusable for TerminalPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for TerminalPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = self.main.upgrade().map(|main| {
            render_scope(
                &self.main,
                main.read(cx),
                Scope::Global,
                "terminal-panel",
                cx,
            )
        });
        div().size_full().p_2().flex().flex_col().children(body)
    }
}

/// Whether `state` (or a panel nested in it) is the named panel.
fn holds(state: &PanelState, name: &str) -> bool {
    state.panel_name == name || state.children.iter().any(|c| holds(c, name))
}

/// Whether any dock of a dumped dock area holds the named panel.
fn dock_holds(state: &DockAreaState, name: &str) -> bool {
    std::iter::once(&state.center)
        .chain(
            [&state.left_dock, &state.right_dock, &state.bottom_dock]
                .into_iter()
                .flatten()
                .map(|d| d.panel()),
        )
        .any(|root| holds(root, name))
}

/// The panel the dock holds now, if any (the last one built).
pub fn terminal_panel(cx: &App) -> Option<Entity<TerminalPanel>> {
    cx.try_global::<Slot>().and_then(|slot| slot.0.upgrade())
}

impl Main {
    /// Whether the dock held the terminal panel when it last changed (a
    /// click in the nav runs inside the nav panel, which a dump cannot read).
    pub(crate) fn terminal_panel_shown(&self) -> bool {
        self.terminal.panel
    }

    /// Reads the dock again for the panel; called whenever the dock changed.
    pub(crate) fn sync_terminal_panel(&mut self, cx: &App) {
        self.terminal.panel = dock_holds(&self.dock.read(cx).dump(cx), PANEL);
    }

    /// Starts the Global scope's shells in the workspace folder, once.
    pub(crate) fn start_global_terminal(&mut self, cx: &mut Context<Self>) {
        if matches!(
            self.terminal.sessions.get(&Scope::Global),
            Some(Entry::Live(_))
        ) {
            return;
        }
        let entry = self.start_terminal(Scope::Global, workspace_dir(), cx);
        self.terminal.sessions.insert(Scope::Global, entry);
    }

    /// `#/terminal`: reveals the panel and hands the keyboard to its active
    /// pane. The screen, the nav and the cursor stay as they were.
    pub(crate) fn reveal_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.start_global_terminal(cx);
        let shown = self.terminal_panel_shown();
        let panel = terminal_panel(cx).filter(|_| shown);
        let dock = self.dock.clone();
        dock.update(cx, |d, cx| {
            // The dock the panel sits in (the person may have moved it), else
            // the right one it is added to.
            let mut at = DockPlacement::Right;
            match panel {
                Some(panel) => {
                    let id = PanelId::from(panel.entity_id());
                    if let Some(found) = [DockPlacement::Left, DockPlacement::Bottom]
                        .into_iter()
                        .find(|p| d.layout(*p).is_some_and(|t| t.contains_panel(id)))
                    {
                        at = found;
                    }
                    d.select_panel(id, window, cx);
                }
                None => {
                    let panel: Entity<TerminalPanel> = cx.new(TerminalPanel::new);
                    d.add_panel_view(
                        panel_handle(panel),
                        DockPlacement::Right,
                        Some(px(WIDTH)),
                        window,
                        cx,
                    );
                }
            }
            if d.has_dock(at) && !d.is_dock_open(at) {
                d.toggle_dock(at, window, cx);
            }
        });
        if let Some(view) = self.terminal_view(Scope::Global) {
            let focus = view.read(cx).focus.clone();
            cx.defer_in(window, move |_, window, cx| window.focus(&focus, cx));
        }
        cx.notify();
    }
}
