//! The two dock panels of the shell (task 2893): the nav on the left and the
//! screen in the center. Both only draw what `Main` holds and tell it what
//! the person chose, so the layout can be rebuilt from the saved dock state
//! without either of them carrying any of it.

use crate::nav_order::{self, Zone};
use crate::panes::Pane;
use crate::theme::{self, tokens};
use crate::{Main, NavDown, NavOpen, NavRow, NavUp};
use crate::{
    ambient, artifacts, board, cc, cc_session, files, git_view, inbox, kb, library, live, prefs,
    route, settings, terminal, watcher, workflows,
};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Context, Div, EventEmitter, FocusHandle, Focusable, Global,
    Hsla, InteractiveElement, IntoElement, ParentElement, Render, Role, SharedString, Stateful,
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

/// The web's `title` on a control that shows an icon where the web does
/// (task 2988): a tooltip, since the word is no longer on screen. The
/// accessible label stays the one `tagged` gave it.
pub fn tip(el: Stateful<Div>, text: impl Into<SharedString>) -> Stateful<Div> {
    let text = text.into();
    el.tooltip(move |window, cx| {
        gpui_component::tooltip::Tooltip::new(text.clone()).build(window, cx)
    })
}

/// A dock panel's title as the web's `.dock-tab.active` (App.css): the grip,
/// then the label at 0.8rem / 600 in `--text-h` over a 2px `--cyan` underline.
/// `active` comes from the panel's `Panel::set_active`.
pub(crate) fn dock_tab(label: &'static str, active: bool, cx: &App) -> impl IntoElement + use<> {
    dock_tab_text(label.into(), active, cx)
}

/// [`dock_tab`] for a title the app only learns at run time (a plugin's).
pub(crate) fn dock_tab_text(
    label: SharedString,
    active: bool,
    cx: &App,
) -> impl IntoElement + use<> {
    let p = theme::palette(cx);
    let selector = format!("dock-tab-active-{}", label.to_lowercase().replace(' ', "-"));
    div()
        .flex()
        .items_center()
        .gap(px(6.4))
        .text_size(px(12.8))
        .font_weight(tokens::WEIGHT_HEADING)
        .child(div().text_color(p.muted.opacity(0.7)).child("⠿"))
        .child(
            // The web's `.dock-tab.active`: only the shown tab is underlined.
            div()
                .border_b_2()
                .border_color(if active {
                    p.cyan
                } else {
                    Hsla::transparent_black()
                })
                .when(active, |d| d.debug_selector(move || selector))
                .text_color(if active { p.text_h } else { p.muted })
                .child(label),
        )
}

/// The title bar behind [`dock_tab`]: the web's `.dock-tabs` `--surface` strip.
pub(crate) fn dock_tab_style(cx: &App) -> Option<TitleStyle> {
    let p = theme::palette(cx);
    Some(TitleStyle {
        background: p.surface,
        foreground: p.text_h,
    })
}

pub struct NavPanel {
    main: WeakEntity<Main>,
    focus: FocusHandle,
    /// The nav mark's repaint timer is running.
    ticking: bool,
}

impl NavPanel {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let shell = cx.global::<Shell>();
        let (main, focus) = (shell.main.clone(), shell.nav_focus.clone());
        if let Some(main) = main.upgrade() {
            cx.observe(&main, |_, _, cx| cx.notify()).detach();
        }
        NavPanel {
            main,
            focus,
            ticking: false,
        }
    }

    /// Repaints every [`prefs::appearance::MARK_TICK`] while the mark shows,
    /// as the Appearance tab's previews do, by notifying `Main` (every panel
    /// observes it), not the nav alone: a frame that re-renders one view
    /// reuses the others' cached prepaint, which pushes no accessibility
    /// nodes, so the rest of the window drops out of the AX tree (task 3008).
    fn start_mark_tick(&mut self, cx: &mut Context<Self>) {
        if self.ticking {
            return;
        }
        self.ticking = true;
        let executor = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            loop {
                executor.timer(prefs::appearance::MARK_TICK).await;
                let keep = this.update(cx, |this, cx| {
                    let main = this.main.upgrade().filter(|m| m.read(cx).nav_mark);
                    match main {
                        Some(main) => main.update(cx, |_, cx| cx.notify()),
                        None => this.ticking = false,
                    }
                    this.ticking
                });
                if !matches!(keep, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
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
    /// The tab, and the web's `.nav-dock-close` / `.dock-tab-close` ×
    /// ("Close Navigate"): it hides the nav as the header's `nav-toggle`
    /// does, so only while the nav's dock is the left one (task 2993).
    fn title(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let in_left = self.main.upgrade().is_some_and(|main| {
            main.read(cx)
                .dock
                .read(cx)
                .has_dock(gpui_component::dock::DockPlacement::Left)
        });
        let p = theme::palette(cx);
        let (muted, text_h, raised) = (p.muted, p.text_h, p.surface_raised);
        div()
            .flex()
            .items_center()
            .gap(px(6.4))
            .child(dock_tab("Navigate", true, cx))
            .when(in_left, |d| {
                d.child(tip(
                    tagged("nav-close".to_string(), "Close Navigate")
                        // `.nav-dock-close`: 0 .3rem, a 1px clear border,
                        // `--text-h` on `--surface-raised` under the pointer.
                        .px(px(4.8))
                        .border_1()
                        .border_color(Hsla::transparent_black())
                        .text_size(px(12.8))
                        .line_height(gpui::relative(1.2))
                        .text_color(muted)
                        .hover(move |s| s.text_color(text_h).bg(raised))
                        // Not the tab's own press (select, drag).
                        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(|this, _, window, cx| {
                            cx.stop_propagation();
                            this.main.update(cx, |m, cx| m.toggle_nav(window, cx)).ok();
                        }))
                        .child("×"),
                    "Close Navigate",
                ))
            })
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

/// A project row dragged within the nav (task 2943).
#[derive(Clone)]
struct DraggedProject {
    id: i64,
}

/// What follows the pointer while a project row is dragged.
struct ProjectGhost(SharedString);

impl Render for ProjectGhost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py_1()
            .rounded(cx.theme().radius)
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().popover)
            .child(self.0.clone())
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
        // `.nav-orb`: the animated mark over the list, while the setting is on.
        let nav_mark = self.main.upgrade().and_then(|main| {
            let m = main.read(cx);
            m.nav_mark.then(|| {
                let skin = prefs::appearance::nav_skin(m.mark_skin.as_deref());
                let mode = prefs::mark::nav_mode(m.live.paused(), m.live.speaking().is_some());
                let t = m.mark_clock.elapsed().as_secs_f32();
                let level = prefs::mark::preview_level(mode, t);
                (skin, mode, t, level)
            })
        });
        if nav_mark.is_some() {
            self.start_mark_tick(cx);
        }
        let (projects_open, hint, error) = match self.main.upgrade() {
            Some(main) => {
                let m = main.read(cx);
                // A drop target only while a drag is in flight; a drag that
                // ended off the nav leaves no stale line.
                let hint = m.nav_hint.filter(|_| cx.has_active_drag());
                (m.projects_open, hint, m.nav_error.clone())
            }
            None => (true, None, None),
        };
        let p = theme::palette(cx).clone();
        // The web's `.nav-item` / `.nav-projects a`: 0.85rem / 600, .25rem .5rem,
        // square, a 2px left edge that is `--cyan` on the open screen over a
        // cyan .06 wash; hover (and the keyboard cursor) is `--surface` with
        // `--cyan` text.
        let row_of = |row: &NavRow, cx: &mut Context<Self>| {
            let target = row.route.clone();
            let label = row.label.clone();
            let is_cursor = target == cursor;
            let is_screen = target == screen;
            let id = route::nav_id(&target);
            let (surface, cyan) = (p.surface, p.cyan);
            let drop_zone = route::project_id(&target)
                .and_then(|id| hint.filter(|(over, _)| *over == id))
                .map(|(_, zone)| zone);
            tagged(id, label.clone())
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
                // `.nav-drop-into`: the row the drop would nest into.
                .when(drop_zone == Some(Zone::Into), |d| {
                    d.bg(cyan.opacity(0.18)).text_color(cyan)
                })
                .on_click(cx.listener(move |this, _, window, cx| {
                    window.focus(&this.focus, cx);
                    let target = target.clone();
                    this.main
                        .update(cx, |m, cx| m.open(target, window, cx))
                        .ok();
                }))
                .child(label)
        };
        let mut children: Vec<AnyElement> = Vec::new();
        for row in &rows {
            let Some(project) = route::project_id(&row.route) else {
                children.push(row_of(row, cx).into_any_element());
                continue;
            };
            // The Projects section header (`.nav-section` .5rem above,
            // `.nav-projects` .25rem below), a button that folds the list.
            if children.len() == route::GLOBALS.len() {
                children.push(projects_header(projects_open, &p, cx));
            }
            children.push(project_row(
                row,
                project,
                &self.main,
                row_of(row, cx),
                hint,
                &p,
                cx,
            ));
        }
        // The header shows with no project rows too: that is how a folded
        // list is opened again.
        if children.len() == route::GLOBALS.len() {
            children.push(projects_header(projects_open, &p, cx));
        }
        children.extend(error.map(|e| {
            tagged("nav-error".to_string(), e.clone())
                .role(Role::Label)
                .px(tokens::SPACE_0_5)
                .text_size(tokens::TEXT_SM)
                .text_color(p.red)
                .child(e)
                .into_any_element()
        }));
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
            .children(nav_mark.map(|(skin, mode, t, level)| {
                tagged("nav-mark".to_string(), "Naru")
                    .role(Role::Image)
                    .flex_none()
                    .h(px(112.))
                    .mt(tokens::SPACE_0_25)
                    .mx(tokens::SPACE_1)
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(p.panel)
                    .border_1()
                    .border_color(p.ring)
                    .rounded(tokens::RADIUS_MD)
                    .overflow_hidden()
                    .child(
                        div()
                            .size(px(80.))
                            .child(prefs::mark::mark_in(skin, mode, t, level)),
                    )
            }))
            .child(
                div()
                    .id("nav-rows")
                    .flex_1()
                    .min_h(px(0.))
                    .overflow_y_scroll()
                    // `.sidebar`'s 1rem 1rem 0.
                    .pt(tokens::SPACE_1)
                    .px(tokens::SPACE_1)
                    .children(children),
            )
            .children(indicator)
    }
}

/// The web's Projects section header (`.nav-section`): the label and a caret,
/// folding the whole project list. Ephemeral, as the web's `useState`.
fn projects_header(open: bool, p: &theme::Palette, cx: &mut Context<NavPanel>) -> AnyElement {
    let (surface, cyan) = (p.surface, p.cyan);
    let label = if open {
        "Collapse Projects"
    } else {
        "Expand Projects"
    };
    tagged("nav-projects-toggle".to_string(), label)
        .mt(tokens::SPACE_0_5)
        .mb(tokens::SPACE_0_25)
        .px(tokens::SPACE_0_5)
        .py(tokens::SPACE_0_25)
        .flex()
        .items_center()
        .justify_between()
        .border_l_2()
        .border_color(Hsla::transparent_black())
        .text_size(tokens::TEXT_SM)
        .font_weight(tokens::WEIGHT_HEADING)
        .text_color(p.text)
        .hover(move |s| s.bg(surface).text_color(cyan))
        .on_click(cx.listener(|this, _, _, cx| {
            this.main.update(cx, |m, cx| m.toggle_projects(cx)).ok();
        }))
        .child("Projects")
        .child(
            div()
                .text_color(p.muted)
                .child(if open { "▾" } else { "▸" }),
        )
        .into_any_element()
}

/// A project's row in the tree: the web's `.nav-subtree-caret` (a control for
/// a project with children, a spacer of its width for a leaf), then the row,
/// which is the drag handle and the drop target. The drop's zone is read from
/// where in the row the pointer is: a cyan line on the edge for before and
/// after, a wash (drawn by the row) for into.
fn project_row(
    row: &NavRow,
    id: i64,
    main: &WeakEntity<Main>,
    inner: Stateful<Div>,
    hint: Option<(i64, Zone)>,
    p: &theme::Palette,
    cx: &mut Context<NavPanel>,
) -> AnyElement {
    let caret = match row.subtree {
        Some(collapsed) => {
            let label = if collapsed {
                format!("Expand {}'s subprojects", row.label)
            } else {
                format!("Collapse {}'s subprojects", row.label)
            };
            let cyan = p.cyan;
            tagged(format!("nav-collapse-{id}"), label)
                .w(px(14.))
                .flex_none()
                .text_size(tokens::TEXT_SM)
                .text_color(p.muted)
                .hover(move |s| s.text_color(cyan))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.main.update(cx, |m, cx| m.toggle_subtree(id, cx)).ok();
                }))
                .child(if collapsed { "▸" } else { "▾" })
                .into_any_element()
        }
        None => div().w(px(14.)).flex_none().into_any_element(),
    };
    let (hover, drop) = (main.clone(), main.clone());
    let ghost = SharedString::from(row.label.clone());
    let line = |at: Zone| {
        let name = if at == Zone::Before {
            "before"
        } else {
            "after"
        };
        let selector = format!("nav-drop-{name}-{id}");
        hint.filter(|(over, zone)| *over == id && *zone == at)
            .map(|_| {
                div()
                    .debug_selector(move || selector)
                    .absolute()
                    .left_0()
                    .right_0()
                    .h(px(2.))
                    .bg(p.cyan)
                    .map(|d| {
                        if at == Zone::Before {
                            d.top_0()
                        } else {
                            d.bottom_0()
                        }
                    })
            })
    };
    div()
        .relative()
        .flex()
        .items_center()
        .ml(px(12. * row.depth as f32))
        .child(caret)
        .child(
            inner
                .flex_1()
                .min_w(px(0.))
                .on_drag(DraggedProject { id }, move |_, _, _, cx| {
                    cx.new(|_| ProjectGhost(ghost.clone()))
                })
                .on_drag_move::<DraggedProject>(move |e, _, cx| {
                    let over = e.bounds.contains(&e.event.position) && e.drag(cx).id != id;
                    let zone = over.then(|| {
                        nav_order::zone_for_offset(
                            f32::from(e.event.position.y - e.bounds.origin.y),
                            f32::from(e.bounds.size.height),
                        )
                    });
                    hover.update(cx, |m, cx| m.nav_hover(id, zone, cx)).ok();
                })
                .on_drop(move |d: &DraggedProject, window, cx| {
                    let dragged = d.id;
                    drop.update(cx, |m, cx| m.nav_drop(dragged, id, window, cx))
                        .ok();
                }),
        )
        .children(line(Zone::Before))
        .children(line(Zone::After))
        .into_any_element()
}

pub struct ScreenPanel {
    main: WeakEntity<Main>,
    focus: FocusHandle,
    /// Whether this is its group's shown tab (`Panel::set_active`).
    active: bool,
}

impl ScreenPanel {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let main = cx.global::<Shell>().main.clone();
        if let Some(main) = main.upgrade() {
            cx.observe(&main, |_, _, cx| cx.notify()).detach();
        }
        crate::panes::remember(Pane::Main, cx.weak_entity(), cx);
        ScreenPanel {
            main,
            focus: cx.focus_handle(),
            active: false,
        }
    }
}

impl BasePanel for ScreenPanel {
    fn panel_name(&self) -> &'static str {
        SCREEN
    }
    // As the web's Main: closed from its tab, reopened from the `⋯` menu or
    // by any navigation (`Main::open`).
    fn zoomable(&self, _: &App) -> bool {
        false
    }
    fn set_active(&mut self, active: bool, _: &mut Window, cx: &mut Context<Self>) {
        self.active = active;
        cx.notify();
    }
}

impl Panel for ScreenPanel {
    fn title(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        dock_tab(Pane::Main.label(), self.active, cx)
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
        let ambient_head = main.as_ref().and_then(|m| ambient::head(m.read(cx), cx));
        // A project page's `.project-heading`: the version badge beside the
        // name and the description, muted, beside both.
        let project_head = main.as_ref().and_then(|m| {
            let state = m.read(cx);
            let id = route::project_id(&state.screen())?;
            let project = state.project_list().iter().find(|p| p.id == id)?;
            Some((
                state.board.version(id).map(|v| {
                    if v.starts_with('v') {
                        v.to_string()
                    } else {
                        format!("v{v}")
                    }
                }),
                id,
                project.description.clone().filter(|d| !d.is_empty()),
            ))
        });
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
        crate::panes::body(Pane::Main)
            .p_4()
            .gap_2()
            .child(match ambient_head {
                // Ambient's `.ambient-head`: the dot inside the h1, the status
                // beside it, .9rem apart.
                Some((dot, status)) => div()
                    .flex()
                    .flex_wrap()
                    // GPUI's baseline does not reach into the flex h1; the
                    // bottoms line up to within about 1.5px of it.
                    .items_end()
                    .gap(px(14.4))
                    .child(
                        theme::h1(tagged("screen-title".to_string(), title.clone()), cx)
                            .role(Role::Label)
                            .flex()
                            .items_center()
                            .gap(tokens::SPACE_0_5)
                            .child(dot)
                            .child(title),
                    )
                    .child(status)
                    .into_any_element(),
                None => {
                    let h1 = theme::h1(tagged("screen-title".to_string(), title.clone()), cx)
                        .role(Role::Label)
                        .child(title);
                    match project_head {
                        None => h1.into_any_element(),
                        Some((version, id, description)) => {
                            let p = theme::palette(cx);
                            // `.project-heading`: wraps, .75rem apart; GPUI has no
                            // baseline, so the bottoms line up.
                            div()
                                .flex()
                                .flex_wrap()
                                .items_end()
                                .gap_x(tokens::SPACE_0_75)
                                .child(h1.flex().items_center().when_some(version, |d, version| {
                                    // `.badge.project-version-badge`:
                                    // muted on `--border`, not uppercased.
                                    d.child(
                                        tagged("project-version".to_string(), version.clone())
                                            .role(Role::Label)
                                            .ml(tokens::SPACE_0_5)
                                            .px(px(6.4))
                                            .rounded(tokens::RADIUS_SM)
                                            .border_1()
                                            .border_color(p.border)
                                            .bg(p.surface_raised)
                                            .text_size(px(12.8))
                                            .font_weight(gpui::FontWeight::NORMAL)
                                            .text_color(p.muted)
                                            .child(version),
                                    )
                                }))
                                .when_some(self.main.upgrade(), |d, m| {
                                    d.child(board::project_description(
                                        &self.main,
                                        m.read(cx),
                                        id,
                                        description,
                                        cx,
                                    ))
                                })
                                .into_any_element()
                        }
                    }
                }
            })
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
