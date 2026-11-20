//! The two dock panels of the shell (task 2893): the nav on the left and the
//! screen in the center. Both only draw what `Main` holds and tell it what
//! the person chose, so the layout can be rebuilt from the saved dock state
//! without either of them carrying any of it.

use crate::{Main, NavDown, NavOpen, NavUp};
use crate::{
    ambient, artifacts, board, cc, cc_session, files, git_view, inbox, kb, library, live, prefs,
    route, settings, terminal, watcher, workflows,
};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Context, Div, EventEmitter, FocusHandle, Focusable, Global,
    InteractiveElement, IntoElement, ParentElement, Render, Role, SharedString, Stateful,
    StatefulInteractiveElement, Styled, WeakEntity, Window, div, px,
};
use gpui_component::ActiveTheme;
use gpui_component::dock::{BasePanel, Panel, PanelEvent};

pub const NAV: &str = "NavPanel";
pub const SCREEN: &str = "ScreenPanel";

/// What a panel built by the dock (new, or from a saved layout) needs: the
/// shell it belongs to and the focus handle its keys are routed through.
pub struct Shell {
    pub main: WeakEntity<Main>,
    pub nav_focus: FocusHandle,
}

impl Global for Shell {}

/// An element the headless tests (by debug selector) and loki (by AX
/// identifier and label) can find.
pub fn tagged(id: String, label: impl Into<SharedString>) -> Stateful<Div> {
    let selector = id.clone();
    div()
        .id(SharedString::from(id.clone()))
        .role(Role::Button)
        .accessibility_id(id)
        .aria_label(label)
        .debug_selector(move || selector)
}

pub struct NavPanel {
    main: WeakEntity<Main>,
    focus: FocusHandle,
}

impl NavPanel {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let shell = cx.global::<Shell>();
        let (main, focus) = (shell.main.clone(), shell.nav_focus.clone());
        if let Some(main) = main.upgrade() {
            cx.observe(&main, |_, _, cx| cx.notify()).detach();
        }
        NavPanel { main, focus }
    }
}

impl BasePanel for NavPanel {
    fn panel_name(&self) -> &'static str {
        NAV
    }
    // The nav is how the person gets anywhere: it cannot be closed away.
    fn closable(&self, _: &App) -> bool {
        false
    }
    fn zoomable(&self, _: &App) -> bool {
        false
    }
}

impl Panel for NavPanel {
    fn title(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        "Navigate"
    }
}

impl EventEmitter<PanelEvent> for NavPanel {}

impl Focusable for NavPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for NavPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (rows, cursor, screen) = match self.main.upgrade() {
            Some(main) => main.read(cx).nav(),
            None => Default::default(),
        };
        let indicator = self
            .main
            .upgrade()
            .and_then(|main| live::indicator(main.read(cx), cx));
        let theme = cx.theme();
        let (hot, accent, muted) = (theme.list_active, theme.primary, theme.muted_foreground);
        let rows = rows.into_iter().map(|(target, label)| {
            let is_cursor = target == cursor;
            let is_screen = target == screen;
            let id = route::nav_id(&target);
            tagged(id, label.clone())
                .h(px(28.))
                .px_3()
                .flex()
                .items_center()
                .rounded(theme.radius)
                .truncate()
                .when(is_cursor, |d| d.bg(hot))
                .text_color(if is_screen { accent } else { theme.foreground })
                .hover(move |s| s.bg(hot))
                .on_click(cx.listener(move |this, _, window, cx| {
                    window.focus(&this.focus, cx);
                    let target = target.clone();
                    this.main
                        .update(cx, |m, cx| m.open(target, window, cx))
                        .ok();
                }))
                .child(label)
        });
        div()
            .id("nav")
            .key_context("Nav")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &NavUp, _, cx| {
                this.main.update(cx, |m, cx| m.nav_move(-1, cx)).ok();
            }))
            .on_action(cx.listener(|this, _: &NavDown, _, cx| {
                this.main.update(cx, |m, cx| m.nav_move(1, cx)).ok();
            }))
            .on_action(cx.listener(|this, _: &NavOpen, window, cx| {
                this.main.update(cx, |m, cx| m.nav_open(window, cx)).ok();
            }))
            .size_full()
            .flex()
            .flex_col()
            .text_color(muted)
            .child(
                div()
                    .id("nav-rows")
                    .flex_1()
                    .min_h(px(0.))
                    .overflow_y_scroll()
                    .p_1()
                    .children(rows),
            )
            .children(indicator)
    }
}

pub struct ScreenPanel {
    main: WeakEntity<Main>,
    focus: FocusHandle,
}

impl ScreenPanel {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let main = cx.global::<Shell>().main.clone();
        if let Some(main) = main.upgrade() {
            cx.observe(&main, |_, _, cx| cx.notify()).detach();
        }
        ScreenPanel {
            main,
            focus: cx.focus_handle(),
        }
    }
}

impl BasePanel for ScreenPanel {
    fn panel_name(&self) -> &'static str {
        SCREEN
    }
    fn closable(&self, _: &App) -> bool {
        false
    }
    fn zoomable(&self, _: &App) -> bool {
        false
    }
}

impl Panel for ScreenPanel {
    fn title(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        "Screen"
    }
}

impl EventEmitter<PanelEvent> for ScreenPanel {}

impl Focusable for ScreenPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for ScreenPanel {
    // A project shows its board, the inbox, the kb and live their screens; every
    // other route shows its name and says it is not built yet.
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let main = self.main.upgrade();
        let title = match &main {
            Some(main) => main.read(cx).screen_title(),
            None => String::new(),
        };
        let board = main.and_then(|main| {
            let state = main.read(cx);
            board::render(&self.main, state, cx)
                .or_else(|| inbox::render(&self.main, state, cx))
                .or_else(|| kb::render(&self.main, state, cx))
                .or_else(|| live::render(&self.main, state, cx))
                .or_else(|| cc_session::render(&self.main, state, cx))
                .or_else(|| cc::render(&self.main, state, cx))
                .or_else(|| watcher::render(&self.main, state, cx))
                .or_else(|| ambient::render(&self.main, state, cx))
                .or_else(|| artifacts::render(&self.main, state, cx))
                .or_else(|| settings::render(&self.main, state, cx))
                .or_else(|| prefs::render(&self.main, state, cx))
                .or_else(|| library::render(&self.main, state, cx))
                .or_else(|| workflows::render(&self.main, state, cx))
                .or_else(|| files::render(&self.main, state, cx))
                .or_else(|| git_view::render(&self.main, state, cx))
                .or_else(|| terminal::render(&self.main, state, cx))
        });
        let tabs = main_tabs(&self.main, cx);
        let theme = cx.theme();
        div()
            .size_full()
            .p_4()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                tagged("screen-title".to_string(), title.clone())
                    .role(Role::Label)
                    .text_xl()
                    .child(title),
            )
            .children(tabs)
            .when_none(&board, |d| {
                d.child(
                    div()
                        .text_color(theme.muted_foreground)
                        .child("Not built yet"),
                )
            })
            .children(board)
    }
}

/// The tab row of a project screen (task 2908): one button per
/// `route::PROJECT_TABS`, the open one marked ` (selected)` in its label.
/// `None` on any other screen.
fn main_tabs(main: &WeakEntity<Main>, cx: &App) -> Option<AnyElement> {
    let state = main.upgrade()?;
    let screen = state.read(cx).screen();
    let (id, current) = (route::project_id(&screen)?, route::project_tab(&screen)?);
    let theme = cx.theme();
    let (border, accent, hot) = (theme.border, theme.primary, theme.list_active);
    let tabs = route::PROJECT_TABS.iter().map(|&(tab, label)| {
        let on = tab == current;
        let main = main.clone();
        let slug = if tab.is_empty() { "board" } else { tab };
        let aria = if on {
            format!("{label} (selected)")
        } else {
            label.to_string()
        };
        tagged(format!("project-tab-{slug}"), aria)
            .px_2()
            .h(px(26.))
            .flex()
            .items_center()
            .rounded(theme.radius)
            .border_1()
            .border_color(if on { accent } else { border })
            .when(on, |d| d.bg(hot))
            .hover(move |s| s.bg(hot))
            .on_click(move |_, window, cx| {
                let to = route::project_tab_route(id, tab);
                main.update(cx, |m, cx| m.open(to, window, cx)).ok();
            })
            .child(label)
    });
    // The web's "add task" beside the tabs: the create-task form over the board.
    let add = {
        let main = main.clone();
        tagged("project-add-task".to_string(), "Add task".to_string())
            .px_2()
            .h(px(26.))
            .flex()
            .items_center()
            .rounded(theme.radius)
            .border_1()
            .border_color(border)
            .hover(move |s| s.bg(hot))
            .on_click(move |_, window, cx| {
                let to = route::create_task_route(id);
                main.update(cx, |m, cx| m.open(to, window, cx)).ok();
            })
            .child("Add task")
    };
    Some(
        // Wraps on a narrow window: eight tabs and Add task, never wider
        // than the screen (an overflowing row pushed the board's panel out).
        div()
            .flex()
            .flex_wrap()
            .gap_1()
            .children(tabs)
            .child(add)
            .into_any_element(),
    )
}
