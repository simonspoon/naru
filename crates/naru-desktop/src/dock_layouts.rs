//! The web's saved dock layouts (`DockBar` in `DockLayout.tsx`, the store ops
//! in `dockLayout.ts`) in the native header (task 2981): a pill group with one
//! button per layout (the built-ins Talk / Review / Build first), `+` to save
//! the current arrangement under a name, `↺` to put a built-in back to its
//! preset, and `⋮` for the layout's menu (rename, delete, move, restore the
//! default layouts), then the `⋯` panels button.
//!
//! The store is pure (`Store`, unit tested here); `impl Main` below swaps the
//! `DockArea` to a layout and keeps the active layout's saved arrangement
//! live, so a drag, a close or a resize lands in it as on the web. The web's
//! "frozen" lock (unsent ink pins the board) does not apply: the desktop has
//! no pen.

use crate::panels::tagged;
use crate::theme::{self, tokens};
use crate::{Main, NAV_WIDTH, panes};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AppContext as _, Bounds, Context, Div, Entity, InteractiveElement, IntoElement, MouseButton,
    ParentElement, Pixels, Role, Stateful, StatefulInteractiveElement, Styled, Subscription,
    Window, div, px, size,
};
use gpui_component::input::{Escape, Input, InputEvent, InputState};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::cell::Cell;
use std::rc::Rc;

/// Where the store lives in `Layout::panels`, beside `DOCK_KEY`.
pub const LAYOUTS_KEY: &str = "dock_layouts";

/// The built-ins, in the web's `PRESETS` order: `(id, name)`.
pub const PRESETS: [(&str, &str); 3] = [("talk", "Talk"), ("review", "Review"), ("build", "Build")];

pub const DEFAULT_ID: &str = "talk";

fn preset_name(id: &str) -> Option<&'static str> {
    PRESETS.iter().find(|(p, _)| *p == id).map(|(_, n)| *n)
}

/// One saved layout. `state` is the dumped `DockAreaState`; `None` is a
/// built-in still in its preset (the preset is built when it is applied).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Saved {
    pub id: String,
    pub name: String,
    pub builtin: bool,
    #[serde(default)]
    pub state: Option<Value>,
}

/// The layouts, their order and the active one (`DockStore`, `v` 2).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Store {
    pub v: u32,
    pub active: String,
    pub layouts: Vec<Saved>,
}

impl Store {
    /// The three built-ins in their presets, Talk active; `talk` holds the
    /// person's dock from before layouts existed, if there was one.
    pub fn default_with(talk: Option<Value>) -> Store {
        Store {
            v: 2,
            active: DEFAULT_ID.to_string(),
            layouts: PRESETS
                .iter()
                .map(|(id, name)| Saved {
                    id: id.to_string(),
                    name: name.to_string(),
                    builtin: true,
                    state: if *id == DEFAULT_ID {
                        talk.clone()
                    } else {
                        None
                    },
                })
                .collect(),
        }
    }

    /// Total (`parseStore`): garbage is the default store, with `legacy` (the
    /// one dock saved before layouts) as Talk's arrangement; a layout whose
    /// state is not an object is its preset (a built-in) or dropped (a user
    /// one). A built-in is tracked by id, never name, so it may be renamed. A
    /// deleted built-in stays deleted; an empty store is the default one.
    pub fn load(raw: Option<&Value>, legacy: Option<&Value>) -> Store {
        let Some(raw) = raw.and_then(Value::as_object) else {
            return Store::default_with(legacy.cloned());
        };
        let (Some(layouts), Some(1 | 2)) = (
            raw.get("layouts").and_then(Value::as_array),
            raw.get("v").and_then(Value::as_u64),
        ) else {
            return Store::default_with(legacy.cloned());
        };
        let mut out: Vec<Saved> = Vec::new();
        for l in layouts {
            let (Some(id), Some(name)) = (
                l.get("id").and_then(Value::as_str),
                l.get("name").and_then(Value::as_str),
            ) else {
                continue;
            };
            if out.iter().any(|s| s.id == id) {
                continue;
            }
            let builtin = preset_name(id).is_some();
            let state = match l.get("state") {
                Some(v) if v.is_object() => Some(v.clone()),
                _ if builtin => None,
                _ => continue,
            };
            let name = name.trim();
            out.push(Saved {
                id: id.to_string(),
                name: if name.is_empty() { id } else { name }.to_string(),
                builtin,
                state,
            });
        }
        if out.is_empty() {
            return Store::default_with(legacy.cloned());
        }
        let active = raw
            .get("active")
            .and_then(Value::as_str)
            .filter(|a| out.iter().any(|l| l.id == *a))
            .unwrap_or(&out[0].id)
            .to_string();
        Store {
            v: 2,
            active,
            layouts: out,
        }
    }

    pub fn to_value(&self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }

    pub fn active(&self) -> &Saved {
        self.layouts
            .iter()
            .find(|l| l.id == self.active)
            .unwrap_or(&self.layouts[0])
    }

    fn index(&self, id: &str) -> Option<usize> {
        self.layouts.iter().position(|l| l.id == id)
    }

    /// An edit lands in the active layout, live. Whether it changed.
    pub fn update_active(&mut self, state: Value) -> bool {
        let at = self.active().id.clone();
        let Some(l) = self.layouts.iter_mut().find(|l| l.id == at) else {
            return false;
        };
        if l.state.as_ref() == Some(&state) {
            return false;
        }
        l.state = Some(state);
        true
    }

    /// Makes `id` the active layout. Whether that changed anything.
    pub fn select(&mut self, id: &str) -> bool {
        if self.index(id).is_none() || self.active == id {
            return false;
        }
        self.active = id.to_string();
        true
    }

    /// "+": `state` (the live arrangement) under a new name (made unique),
    /// now active. Whether a layout was added.
    pub fn save_as(&mut self, name: &str, state: Value) -> bool {
        let base = name.trim();
        if base.is_empty() {
            return false;
        }
        let mut unique = base.to_string();
        let mut n = 2;
        while self.layouts.iter().any(|l| l.name == unique) {
            unique = format!("{base} {n}");
            n += 1;
        }
        let mut k = self.layouts.len() + 1;
        while self.index(&format!("u-{k}")).is_some() {
            k += 1;
        }
        let id = format!("u-{k}");
        self.active = id.clone();
        self.layouts.push(Saved {
            id,
            name: unique,
            builtin: false,
            state: Some(state),
        });
        true
    }

    /// A built-in goes back to its preset.
    pub fn reset(&mut self, id: &str) -> bool {
        match self.layouts.iter_mut().find(|l| l.id == id && l.builtin) {
            Some(l) => {
                l.state = None;
                true
            }
            None => false,
        }
    }

    /// Any layout, built-in or not, but never the last one. Deleting the
    /// active one falls back to the first.
    pub fn delete(&mut self, id: &str) -> bool {
        let Some(at) = self.index(id) else {
            return false;
        };
        if self.layouts.len() <= 1 {
            return false;
        }
        self.layouts.remove(at);
        if self.active == id {
            self.active = self.layouts[0].id.clone();
        }
        true
    }

    /// Whether `name` is a name `id` could take: trimmed, not empty, not
    /// another layout's.
    pub fn can_rename(&self, id: &str, name: &str) -> bool {
        let next = name.trim();
        self.index(id).is_some()
            && !next.is_empty()
            && !self.layouts.iter().any(|l| l.id != id && l.name == next)
    }

    pub fn rename(&mut self, id: &str, name: &str) -> bool {
        if !self.can_rename(id, name) {
            return false;
        }
        match self.layouts.iter_mut().find(|l| l.id == id) {
            Some(l) if l.name != name.trim() => {
                l.name = name.trim().to_string();
                true
            }
            _ => false,
        }
    }

    /// One step left (-1) or right (+1); the ends do not wrap.
    pub fn move_by(&mut self, id: &str, delta: isize) -> bool {
        let Some(from) = self.index(id) else {
            return false;
        };
        let Some(to) = from
            .checked_add_signed(delta)
            .filter(|t| *t < self.layouts.len())
        else {
            return false;
        };
        self.layouts.swap(from, to);
        true
    }

    /// The built-ins (by id) the store no longer holds.
    pub fn missing_builtins(&self) -> Vec<&'static str> {
        PRESETS
            .iter()
            .map(|(id, _)| *id)
            .filter(|id| self.index(id).is_none())
            .collect()
    }

    /// Appends each missing built-in in its preset (a name another layout
    /// wears gets a number); every layout still there is untouched.
    pub fn restore_defaults(&mut self) -> bool {
        let missing = self.missing_builtins();
        for id in &missing {
            let base = preset_name(id).unwrap_or(id);
            let mut name = base.to_string();
            let mut n = 2;
            while self.layouts.iter().any(|l| l.name == name) {
                name = format!("{base} {n}");
                n += 1;
            }
            self.layouts.push(Saved {
                id: id.to_string(),
                name,
                builtin: true,
                state: None,
            });
        }
        !missing.is_empty()
    }
}

/// The bar's own state: the `+` / rename inputs, the open layout menu and the
/// `⋮` button's last-drawn bounds (where the menu hangs).
#[derive(Default)]
pub struct Bar {
    /// The `+` input, while naming a new layout.
    adding: Option<Entity<InputState>>,
    /// The layout being renamed in place, and its input.
    renaming: Option<(String, Entity<InputState>)>,
    /// The rename was refused (empty or taken): the input stays, marked.
    invalid: bool,
    /// The layout whose menu is open.
    menu: Option<String>,
    anchor: Rc<Cell<Bounds<Pixels>>>,
    subs: Vec<Subscription>,
}

impl Bar {
    pub fn naming(&self) -> bool {
        self.adding.is_some()
    }
}

impl Main {
    /// The saved layouts, as the header shows them.
    pub fn dock_layouts(&self) -> &Store {
        &self.dock_layouts
    }

    /// Whether the active layout's menu (or any) is open.
    pub fn layout_menu_open(&self) -> bool {
        self.layout_bar.menu.is_some()
    }

    /// Whether the rename or the `+` input is showing.
    pub fn layout_name_input_open(&self) -> bool {
        self.layout_bar.adding.is_some() || self.layout_bar.renaming.is_some()
    }

    /// Writes the store into the layout file.
    fn persist_layouts(&mut self) {
        self.layout
            .panels
            .insert(LAYOUTS_KEY.to_string(), self.dock_layouts.to_value());
        self.save();
    }

    fn close_layout_ui(&mut self) {
        self.layout_bar.adding = None;
        self.layout_bar.renaming = None;
        self.layout_bar.invalid = false;
        self.layout_bar.menu = None;
        self.layout_bar.subs.clear();
    }

    /// Swaps the dock to the active layout's saved arrangement (its preset
    /// when it holds none, or when the saved one will not load).
    fn apply_layout(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let active = self.dock_layouts.active().clone();
        let state = active.state.as_ref().and_then(crate::dock_from_value);
        let dock = self.dock.clone();
        let loaded =
            state.is_some_and(|state| dock.update(cx, |d, cx| d.load(state, window, cx)).is_ok());
        if !loaded {
            let view = window.viewport_size();
            let area = size(
                (view.width - px(NAV_WIDTH)).max(px(300.)),
                (view.height - px(52.)).max(px(300.)),
            );
            let preset = if active.builtin {
                active.id.as_str()
            } else {
                DEFAULT_ID
            };
            let center = panes::preset_center(preset, area, cx);
            dock.update(cx, |d, cx| d.set_center(center, window, cx));
        }
        // A dock saved closed would hide the nav for good; the person's own
        // hiding is `nav_pref.hidden`.
        let hidden = self.nav_pref.hidden;
        dock.update(cx, |d, cx| {
            for at in [
                gpui_component::dock::DockPlacement::Left,
                gpui_component::dock::DockPlacement::Right,
                gpui_component::dock::DockPlacement::Bottom,
            ] {
                let want = !(hidden && at == gpui_component::dock::DockPlacement::Left);
                if d.has_dock(at) && d.is_dock_open(at) != want {
                    d.toggle_dock(at, window, cx);
                }
            }
        });
        cx.notify();
    }

    /// A layout button.
    pub(crate) fn select_layout(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.close_layout_ui();
        if self.dock_layouts.select(id) {
            self.persist_layouts();
            self.apply_layout(window, cx);
        }
        cx.notify();
    }

    /// `↺`: the active built-in back to its preset.
    pub(crate) fn reset_layout(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.close_layout_ui();
        if self.dock_layouts.reset(id) {
            self.persist_layouts();
            if self.dock_layouts.active == id {
                self.apply_layout(window, cx);
            }
        }
        cx.notify();
    }

    fn start_add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_layout_ui();
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Layout name"));
        let sub = cx.subscribe_in(
            &input,
            window,
            |this, input, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. } => {
                    let name = input.read(cx).value().to_string();
                    this.finish_add(&name, window, cx);
                }
                InputEvent::Blur => this.cancel_layout_input(cx),
                _ => {}
            },
        );
        input.update(cx, |i, cx| i.focus(window, cx));
        self.layout_bar.adding = Some(input);
        self.layout_bar.subs.push(sub);
        cx.notify();
    }

    fn finish_add(&mut self, name: &str, _: &mut Window, cx: &mut Context<Self>) {
        let live = self.dock.read(cx).dump(cx);
        if let Ok(state) = serde_json::to_value(live)
            && self.dock_layouts.save_as(name, state)
        {
            self.persist_layouts();
        }
        self.close_layout_ui();
        cx.notify();
    }

    fn start_rename(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(name) = self
            .dock_layouts
            .layouts
            .iter()
            .find(|l| l.id == id)
            .map(|l| l.name.clone())
        else {
            return;
        };
        self.close_layout_ui();
        let input = cx.new(|cx| InputState::new(window, cx).default_value(name));
        let target = id.to_string();
        let sub = cx.subscribe_in(
            &input,
            window,
            move |this, input, event: &InputEvent, _, cx| match event {
                InputEvent::PressEnter { .. } => {
                    let name = input.read(cx).value().to_string();
                    // An empty or taken name keeps the input open, marked,
                    // rather than losing what was typed.
                    if this.dock_layouts.can_rename(&target, &name) {
                        if this.dock_layouts.rename(&target, &name) {
                            this.persist_layouts();
                        }
                        this.close_layout_ui();
                    } else {
                        this.layout_bar.invalid = true;
                    }
                    cx.notify();
                }
                InputEvent::Blur => this.cancel_layout_input(cx),
                _ => {}
            },
        );
        input.update(cx, |i, cx| i.focus(window, cx));
        self.layout_bar.renaming = Some((id.to_string(), input));
        self.layout_bar.subs.push(sub);
        cx.notify();
    }

    fn cancel_layout_input(&mut self, cx: &mut Context<Self>) {
        // Blur also follows a successful Enter (the input is gone by then).
        if self.layout_bar.adding.is_some() || self.layout_bar.renaming.is_some() {
            self.close_layout_ui();
            cx.notify();
        }
    }

    fn open_layout_menu(&mut self, id: &str, cx: &mut Context<Self>) {
        let open = self.layout_bar.menu.as_deref() == Some(id);
        self.close_layout_ui();
        if !open {
            self.layout_bar.menu = Some(id.to_string());
        }
        cx.notify();
    }

    /// The header's centre: the layout pills, then the `⋯` panels button.
    pub(crate) fn render_layout_bar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = theme::palette(cx).clone();
        let current = self.dock_layouts.active().clone();
        let pill = |id: String, label: String, on: bool| -> Stateful<Div> {
            let (text, hover, cyan, surface) = (p.text, p.surface_hover, p.cyan, p.surface_hover);
            tagged(id, label)
                .flex_none()
                .whitespace_nowrap()
                .px(px(12.8))
                .py(px(3.))
                .rounded(tokens::RADIUS_PILL)
                .border_1()
                .border_color(if on {
                    p.ring_focus
                } else {
                    gpui::Hsla::transparent_black()
                })
                .text_size(px(12.8))
                // Keeps the bar within the header's 35px buttons.
                .line_height(px(19.))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(if on { cyan } else { p.muted })
                .when(on, |d| d.bg(surface))
                .when(!on, |d| d.hover(move |s| s.bg(hover).text_color(text)))
        };
        let field = |input: &Entity<InputState>, invalid: bool, label: String| {
            div()
                .debug_selector(|| "layout-name-input".to_string())
                .w(px(128.))
                .px(px(9.6))
                .py(px(3.2))
                .rounded(tokens::RADIUS_PILL)
                .border_1()
                .border_color(if invalid { p.red } else { p.border })
                .bg(p.surface_field)
                .child(
                    Input::new(input)
                        .appearance(false)
                        .text_size(px(12.8))
                        .accessibility_id("layout-name-input")
                        .aria_label(label),
                )
        };
        let layouts = self.dock_layouts.layouts.iter().map(|l| {
            let id = l.id.clone();
            if let Some((rid, input)) = &self.layout_bar.renaming
                && *rid == l.id
            {
                return field(
                    input,
                    self.layout_bar.invalid,
                    format!("Rename layout {}", l.name),
                )
                .into_any_element();
            }
            let (select, menu) = (id.clone(), id.clone());
            let on = l.id == self.dock_layouts.active;
            // The accessible name says which one is on (`aria-pressed`), as
            // the `⋯` menu's rows say ` (open)`.
            let label = if on {
                format!("{} (on)", l.name)
            } else {
                l.name.clone()
            };
            pill(format!("layout-{id}"), label, on)
                .on_click(
                    cx.listener(move |this, _, window, cx| this.select_layout(&select, window, cx)),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, _, _, cx| this.open_layout_menu(&menu, cx)),
                )
                .child(l.name.clone())
                .into_any_element()
        });
        let add = match &self.layout_bar.adding {
            Some(input) => field(input, false, "New layout name".to_string()).into_any_element(),
            None => pill(
                "layout-add".to_string(),
                "Save this arrangement as a new layout".into(),
                false,
            )
            .px(px(12.8))
            .on_click(cx.listener(|this, _, window, cx| this.start_add(window, cx)))
            .child("+")
            .into_any_element(),
        };
        let reset = current.builtin.then(|| {
            let id = current.id.clone();
            pill(
                "layout-reset".to_string(),
                format!("Reset {} to its preset", current.name),
                false,
            )
            .px(px(8.))
            .on_click(cx.listener(move |this, _, window, cx| this.reset_layout(&id, window, cx)))
            .child("↺")
        });
        let menu_id = current.id.clone();
        let anchor = self.layout_bar.anchor.clone();
        let menu_button = pill(
            "layout-menu".to_string(),
            format!("Layout options for {}", current.name),
            false,
        )
        .px(px(8.))
        .on_click(cx.listener(move |this, _, _, cx| this.open_layout_menu(&menu_id, cx)))
        .child("⋮")
        .child(
            gpui::canvas(move |bounds, _, _| anchor.set(bounds), |_, _, _, _| {})
                .absolute()
                .size_full(),
        )
        .relative();
        let group = div()
            .id("layout-bar")
            .flex_none()
            .flex()
            .items_center()
            .gap(px(2.))
            .p(px(3.))
            .rounded(tokens::RADIUS_PILL)
            .bg(p.surface)
            .border_1()
            .border_color(p.ring)
            .role(Role::Group)
            .aria_label("Saved layouts")
            // Escape reaches here before a focused text field swallows it.
            .capture_action(cx.listener(|this, _: &Escape, _, cx| {
                if this.layout_name_input_open() || this.layout_menu_open() {
                    this.close_layout_ui();
                    cx.notify();
                    cx.stop_propagation();
                }
            }))
            .children(layouts)
            .child(add)
            .children(reset)
            .child(menu_button);
        div()
            .flex()
            .items_center()
            .gap(tokens::SPACE_0_5)
            .child(group)
            .child(self.render_panels_button(cx))
    }

    /// The open layout's menu, hung under the `⋮` button.
    pub(crate) fn render_layout_menu(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let target = self.layout_bar.menu.as_ref()?;
        let layout = self.dock_layouts.layouts.iter().find(|l| l.id == *target)?;
        let at = self.dock_layouts.index(target)?;
        let last = self.dock_layouts.layouts.len() - 1;
        let p = theme::palette(cx).clone();
        let anchor = self.layout_bar.anchor.get();
        let mut glow = gpui::BoxShadow::new(px(0.), px(0.), p.cyan.opacity(0.2));
        glow.blur_radius = px(24.);
        let (surface, cyan) = (p.surface, p.cyan);
        let item = |id: &'static str, label: &'static str, enabled: bool| {
            tagged(format!("layout-menu-{id}"), label)
                .px(px(9.6))
                .py(px(6.4))
                .rounded(tokens::RADIUS_SM)
                .text_size(tokens::TEXT_CONTROL)
                .text_color(if enabled {
                    p.text
                } else {
                    p.muted.opacity(0.5)
                })
                .when(enabled, |d| {
                    d.hover(move |s| s.bg(surface).text_color(cyan))
                })
                .child(label)
        };
        let id = target.clone();
        let (rename, delete, left, right) = (id.clone(), id.clone(), id.clone(), id.clone());
        let can_restore = !self.dock_layouts.missing_builtins().is_empty();
        let list = div()
            .debug_selector(|| "layout-menu-list".to_string())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .absolute()
            .top(anchor.origin.y + anchor.size.height + px(6.))
            .left(anchor.origin.x - px(150.))
            .min_w(px(190.))
            .flex()
            .flex_col()
            .p(px(6.4))
            .rounded(tokens::RADIUS_MD)
            .border_1()
            .border_color(p.border)
            .bg(p.panel)
            .shadow(vec![glow])
            .child(
                div()
                    .px(px(8.))
                    .py(px(4.))
                    .font_family(tokens::FONT_MONO)
                    .text_size(tokens::TEXT_XS)
                    .text_color(p.muted)
                    .truncate()
                    .child(layout.name.clone()),
            )
            .child(item("rename", "Rename", true).on_click(
                cx.listener(move |this, _, window, cx| this.start_rename(&rename, window, cx)),
            ))
            .child(
                item("delete", "Delete", self.dock_layouts.layouts.len() > 1).on_click(
                    cx.listener(move |this, _, window, cx| {
                        let was_active = this.dock_layouts.active == delete;
                        if this.dock_layouts.delete(&delete) {
                            this.persist_layouts();
                            if was_active {
                                this.apply_layout(window, cx);
                            }
                        }
                        this.close_layout_ui();
                        cx.notify();
                    }),
                ),
            )
            .child(item("move-left", "Move left", at > 0).on_click(cx.listener(
                move |this, _, _, cx| {
                    if this.dock_layouts.move_by(&left, -1) {
                        this.persist_layouts();
                    }
                    cx.notify();
                },
            )))
            .child(
                item("move-right", "Move right", at < last).on_click(cx.listener(
                    move |this, _, _, cx| {
                        if this.dock_layouts.move_by(&right, 1) {
                            this.persist_layouts();
                        }
                        cx.notify();
                    },
                )),
            )
            .child(
                item("restore", "Restore default layouts", can_restore).on_click(cx.listener(
                    |this, _, _, cx| {
                        if this.dock_layouts.restore_defaults() {
                            this.persist_layouts();
                        }
                        this.close_layout_ui();
                        cx.notify();
                    },
                )),
            );
        Some(
            div()
                .id("layout-menu-backdrop")
                .occlude()
                .absolute()
                .inset_0()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.close_layout_ui();
                        cx.notify();
                    }),
                )
                .child(list),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn names(s: &Store) -> Vec<&str> {
        s.layouts.iter().map(|l| l.name.as_str()).collect()
    }

    fn ids(s: &Store) -> Vec<&str> {
        s.layouts.iter().map(|l| l.id.as_str()).collect()
    }

    #[test]
    fn the_default_store_holds_the_three_built_ins_with_talk_active() {
        let s = Store::default_with(None);
        assert_eq!(names(&s), ["Talk", "Review", "Build"]);
        assert_eq!(s.active, "talk");
        assert!(s.layouts.iter().all(|l| l.builtin && l.state.is_none()));
    }

    #[test]
    fn an_existing_dock_becomes_talks_arrangement() {
        let dock = json!({"version": 2, "center": {}});
        let s = Store::load(None, Some(&dock));
        assert_eq!(s.layouts[0].state.as_ref(), Some(&dock));
        assert!(s.layouts[1].state.is_none());
        // Garbage is the same.
        let s = Store::load(Some(&json!("x")), Some(&dock));
        assert_eq!(s.layouts[0].state.as_ref(), Some(&dock));
    }

    #[test]
    fn the_store_round_trips_and_a_bad_layout_is_repaired() {
        let mut s = Store::default_with(None);
        s.save_as("Mine", json!({"a": 1}));
        let back = Store::load(Some(&s.to_value()), None);
        assert_eq!(back, s);

        let raw = json!({"v": 2, "active": "nope", "layouts": [
            {"id": "review", "name": "  ", "builtin": true, "state": 7},
            {"id": "u-1", "name": "Bad", "builtin": false, "state": null},
            {"id": "u-2", "name": "Ok", "builtin": false, "state": {"x": 1}},
            {"id": "u-2", "name": "Twin", "builtin": false, "state": {"x": 2}},
        ]});
        let s = Store::load(Some(&raw), None);
        // A built-in with no usable state is its preset (named by its id when
        // the name is blank); a user one is dropped; a repeated id is ignored;
        // an unknown active falls to the first.
        assert_eq!(ids(&s), ["review", "u-2"]);
        assert_eq!(names(&s), ["review", "Ok"]);
        assert!(s.layouts[0].state.is_none());
        assert_eq!(s.active, "review");
        // A deleted built-in stays deleted; an empty store is the default.
        let empty = json!({"v": 2, "active": "x", "layouts": []});
        assert_eq!(Store::load(Some(&empty), None), Store::default_with(None));
        assert_eq!(
            Store::load(Some(&json!({"v": 3, "layouts": []})), None),
            Store::default_with(None)
        );
    }

    #[test]
    fn an_edit_lands_in_the_active_layout_only() {
        let mut s = Store::default_with(None);
        assert!(s.update_active(json!({"n": 1})));
        assert!(!s.update_active(json!({"n": 1})));
        assert_eq!(s.layouts[0].state, Some(json!({"n": 1})));
        assert!(s.layouts[1].state.is_none());
    }

    #[test]
    fn select_switches_and_ignores_unknown_or_current() {
        let mut s = Store::default_with(None);
        assert!(s.select("build"));
        assert_eq!(s.active, "build");
        assert!(!s.select("build"));
        assert!(!s.select("nope"));
        assert_eq!(s.active, "build");
    }

    #[test]
    fn save_as_names_uniquely_trims_and_activates() {
        let mut s = Store::default_with(None);
        assert!(!s.save_as("   ", json!({})));
        assert!(s.save_as("  Wide ", json!({"w": 1})));
        assert!(s.save_as("Wide", json!({"w": 2})));
        assert!(s.save_as("Talk", json!({})));
        assert_eq!(
            names(&s),
            ["Talk", "Review", "Build", "Wide", "Wide 2", "Talk 2"]
        );
        assert_eq!(s.active, s.layouts[5].id);
        let mut all = ids(&s);
        all.sort();
        all.dedup();
        assert_eq!(all.len(), 6, "ids are unique");
        assert!(!s.layouts[3].builtin);
        assert_eq!(s.layouts[3].state, Some(json!({"w": 1})));
    }

    #[test]
    fn reset_puts_only_a_built_in_back_to_its_preset() {
        let mut s = Store::default_with(Some(json!({"a": 1})));
        assert!(s.reset("talk"));
        assert!(s.layouts[0].state.is_none());
        s.save_as("Mine", json!({"b": 1}));
        let mine = s.active.clone();
        assert!(!s.reset(&mine));
        assert_eq!(s.active().state, Some(json!({"b": 1})));
    }

    #[test]
    fn delete_keeps_one_and_falls_back_to_the_first() {
        let mut s = Store::default_with(None);
        s.select("build");
        assert!(s.delete("build"));
        assert_eq!(s.active, "talk");
        assert!(s.delete("review"));
        assert!(!s.delete("talk"), "never the last one");
        assert!(!s.delete("nope"));
        assert_eq!(names(&s), ["Talk"]);
        // Deleting another layout leaves the active one.
        let mut s = Store::default_with(None);
        s.select("review");
        assert!(s.delete("talk"));
        assert_eq!(s.active, "review");
    }

    #[test]
    fn rename_trims_and_refuses_empty_or_taken_names() {
        let mut s = Store::default_with(None);
        assert!(s.rename("talk", "  Chat "));
        assert_eq!(s.layouts[0].name, "Chat");
        assert!(!s.rename("talk", "   "));
        assert!(!s.rename("talk", "Review"));
        assert!(!s.can_rename("talk", "Build"));
        // Its own name is no clash.
        assert!(s.can_rename("talk", "Chat"));
        assert!(!s.rename("talk", "Chat"), "nothing changed");
        // A built-in is tracked by id: renamed, it is still one.
        assert!(s.layouts[0].builtin);
        assert!(s.missing_builtins().is_empty());
    }

    #[test]
    fn move_steps_one_and_does_not_wrap() {
        let mut s = Store::default_with(None);
        assert!(!s.move_by("talk", -1));
        assert!(s.move_by("talk", 1));
        assert_eq!(ids(&s), ["review", "talk", "build"]);
        assert!(s.move_by("talk", 1));
        assert!(!s.move_by("talk", 1));
        assert_eq!(ids(&s), ["review", "build", "talk"]);
        assert!(!s.move_by("nope", 1));
    }

    #[test]
    fn restore_appends_only_the_missing_built_ins() {
        let mut s = Store::default_with(None);
        s.update_active(json!({"keep": true}));
        s.delete("review");
        s.delete("build");
        s.save_as("Review", json!({}));
        assert_eq!(s.missing_builtins(), ["review", "build"]);
        assert!(s.restore_defaults());
        assert_eq!(names(&s), ["Talk", "Review", "Review 2", "Build"]);
        assert_eq!(s.layouts[0].state, Some(json!({"keep": true})));
        assert!(s.layouts[2].builtin && s.layouts[2].state.is_none());
        assert!(s.missing_builtins().is_empty());
        assert!(!s.restore_defaults());
    }
}
