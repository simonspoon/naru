//! The two dock panels of the shell (task 2893): the nav on the left and the
//! screen in the center. Both only draw what `Main` holds and tell it what
//! the person chose, so the layout can be rebuilt from the saved dock state
//! without either of them carrying any of it.

use crate::theme::{self, tokens};
use crate::{Main, NavDown, NavOpen, NavUp};
use crate::{
    ambient, artifacts, board, cc, cc_session, files, git_view, inbox, kb, library, live, prefs,
    route, settings, terminal, watcher, workflows,
};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Context, Div, EventEmitter, FocusHandle, Focusable, Global, Hsla,
    InteractiveElement, IntoElement, ParentElement, Render, Role, SharedString, Stateful,
    StatefulInteractiveElement, Styled, WeakEntity, Window, div, px,
};
use gpui_component::ActiveTheme;
use gpui_component::dock::{BasePanel, Panel, PanelEvent, TitleStyle};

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

/// A dock panel's title as the web's `.dock-tab.active` (App.css): the grip,
/// then the label at 0.8rem / 600 in `--text-h` over a 2px `--cyan` underline.
/// Each group here holds one panel, so its tab is always the active one.
fn dock_tab(label: &'static str, cx: &App) -> impl IntoElement + use<> {
    let p = theme::palette(cx);
    div()
        .flex()
        .items_center()
        .gap(px(6.4))
        .text_size(px(12.8))
        .font_weight(tokens::WEIGHT_HEADING)
        .child(div().text_color(p.muted.opacity(0.7)).child("⠿"))
        .child(
            div()
                .border_b_2()
                .border_color(p.cyan)
                .text_color(p.text_h)
                .child(label),
        )
}

/// The title bar behind [`dock_tab`]: the web's `.dock-tabs` `--surface` strip.
fn dock_tab_style(cx: &App) -> Option<TitleStyle> {
    let p = theme::palette(cx);
    Some(TitleStyle {
        background: p.surface,
        foreground: p.text_h,
    })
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
    fn title(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        dock_tab("Navigate", cx)
    }
    fn title_style(&self, cx: &App) -> Option<TitleStyle> {
        dock_tab_style(cx)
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
        // A project's nesting depth (`.nav-project-row`, an indent step per level).
        let depth = |route: &str| -> usize {
            let Some(main) = self.main.upgrade() else {
                return 0;
            };
            let projects = main.read(cx).project_list();
            let parent = |id: i64| projects.iter().find(|p| p.id == id)?.parent_id;
            let mut at = route::project_id(route).and_then(parent);
            let mut n = 0;
            // Bounded, so a parent cycle cannot hang the render.
            while let Some(id) = at.filter(|_| n < projects.len()) {
                n += 1;
                at = parent(id);
            }
            n
        };
        let p = theme::palette(cx).clone();
        let first_project = rows
            .iter()
            .position(|(r, _)| route::project_id(r).is_some());
        // The web's `.nav-item` / `.nav-projects a`: 0.85rem / 600, .25rem .5rem,
        // square, a 2px left edge that is `--cyan` on the open screen over a
        // cyan .06 wash; hover (and the keyboard cursor) is `--surface` with
        // `--cyan` text.
        let rows: Vec<AnyElement> = rows
            .into_iter()
            .enumerate()
            .map(|(at, (target, label))| {
                let is_cursor = target == cursor;
                let is_screen = target == screen;
                let id = route::nav_id(&target);
                let indent = px(12. * depth(&target) as f32);
                let (surface, cyan) = (p.surface, p.cyan);
                let row = tagged(id, label.clone())
                    .ml(indent)
                    .px(tokens::SPACE_0_5)
                    .py(tokens::SPACE_0_25)
                    .flex()
                    .items_center()
                    .border_l_2()
                    .border_color(if is_screen {
                        p.cyan
                    } else {
                        Hsla::transparent_black()
                    })
                    .text_size(tokens::TEXT_SM)
                    .font_weight(tokens::WEIGHT_HEADING)
                    .line_height(gpui::relative(1.5))
                    .truncate()
                    .text_color(p.text)
                    .when(is_screen, |d| d.bg(p.cyan.opacity(0.06)))
                    .when(is_cursor && !is_screen, |d| d.bg(surface).text_color(cyan))
                    .hover(move |s| s.bg(surface).text_color(cyan))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        window.focus(&this.focus, cx);
                        let target = target.clone();
                        this.main
                            .update(cx, |m, cx| m.open(target, window, cx))
                            .ok();
                    }))
                    .child(label);
                // The web's Projects section header (`.nav-section` .5rem above,
                // `.nav-projects` .25rem below). Not interactive here: collapsing
                // it is the nav arrangement work (task 2943).
                if first_project != Some(at) {
                    return row.into_any_element();
                }
                div()
                    .child(
                        div()
                            .mt(tokens::SPACE_0_5)
                            .mb(tokens::SPACE_0_25)
                            .px(tokens::SPACE_0_5)
                            .py(tokens::SPACE_0_25)
                            .border_l_2()
                            .border_color(Hsla::transparent_black())
                            .text_size(tokens::TEXT_SM)
                            .font_weight(tokens::WEIGHT_HEADING)
                            .text_color(p.text)
                            .child("Projects"),
                    )
                    .child(row)
                    .into_any_element()
            })
            .collect();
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
            .text_color(p.muted)
            .child(
                div()
                    .id("nav-rows")
                    .flex_1()
                    .min_h(px(0.))
                    .overflow_y_scroll()
                    // `.sidebar`'s 1rem 1rem 0.
                    .pt(tokens::SPACE_1)
                    .px(tokens::SPACE_1)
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
    fn title(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        dock_tab("Screen", cx)
    }
    fn title_style(&self, cx: &App) -> Option<TitleStyle> {
        dock_tab_style(cx)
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
                theme::h1(tagged("screen-title".to_string(), title.clone()), cx)
                    .role(Role::Label)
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

/// A `0 0 <blur>px <colour>` box-shadow.
fn glow(colour: Hsla, blur: f32) -> gpui::BoxShadow {
    let mut s = gpui::BoxShadow::new(px(0.), px(0.), colour);
    s.blur_radius = px(blur);
    s
}

/// The tab row of a project screen (task 2908): one button per
/// `route::PROJECT_TABS`, the open one marked ` (selected)` in its label.
/// `None` on any other screen.
fn main_tabs(main: &WeakEntity<Main>, cx: &App) -> Option<AnyElement> {
    let state = main.upgrade()?;
    let screen = state.read(cx).screen();
    let (id, current) = (route::project_id(&screen)?, route::project_tab(&screen)?);
    let p = theme::palette(cx).clone();
    let tabs = route::PROJECT_TABS.iter().map(|&(tab, label)| {
        let on = tab == current;
        let main = main.clone();
        let slug = if tab.is_empty() { "board" } else { tab };
        let aria = if on {
            format!("{label} (selected)")
        } else {
            label.to_string()
        };
        // `.tabs button`: muted text on a `--border` edge; `.active`: `--cyan`
        // text and edge with an 8px `--cyan-dim` glow.
        let (text, edge) = if on {
            (p.cyan, p.cyan)
        } else {
            (p.muted, p.border)
        };
        theme::button(tagged(format!("project-tab-{slug}"), aria), on, true, cx)
            .text_color(text)
            .border_color(edge)
            .when(on, |d| d.shadow(vec![glow(p.cyan_dim, 8.)]))
            .on_click(move |_, window, cx| {
                let to = route::project_tab_route(id, tab);
                main.update(cx, |m, cx| m.open(to, window, cx)).ok();
            })
            .child(label)
    });
    // The web's "add task" beside the tabs: the create-task form over the board.
    // `.tabs .tabs-action`: parked at the far end, `--cyan` on `--border-bright`.
    let add = {
        let main = main.clone();
        theme::button(
            tagged("project-add-task".to_string(), "Add task".to_string()),
            false,
            true,
            cx,
        )
        .ml_auto()
        .border_color(p.border_bright)
        .on_click(move |_, window, cx| {
            let to = route::create_task_route(id);
            main.update(cx, |m, cx| m.open(to, window, cx)).ok();
        })
        .child("add task")
    };
    Some(
        // Wraps on a narrow window: eight tabs and Add task, never wider
        // than the screen (an overflowing row pushed the board's panel out).
        // `.tabs`: .5rem apart, 1rem above and below.
        div()
            .flex()
            .flex_wrap()
            .gap(tokens::SPACE_0_5)
            .my(tokens::SPACE_0_5)
            .children(tabs)
            .child(add)
            .into_any_element(),
    )
}
