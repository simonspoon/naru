//! Plugin panes in the native dock (task 3029, `docs/plugins.md`,
//! `docs/desktop.md` "Plugin panes"): one dock panel per plugin surface, a
//! plugin's `ui.panel` as `plugin:<id>` and its `ui.page` as
//! `plugin-page:<id>` (the desktop has no page router for plugins), all one
//! registered panel, [`PANEL`], whose plugin and surface ride in the saved
//! dock's panel state.
//!
//! The plugin host runs only inside `naru serve`, so the app reaches it over
//! HTTP: `GET /api/plugins` polled by `Main`, and the rpc, approve, restart
//! and log routes. What a panel shows (the status shells of `PluginShell.tsx`)
//! comes from [`crate::plugins`]; a running plugin's page is its sandboxed
//! frame in a web view of its own, and Rust is "the page" the frame talks to:
//! the pane's task answers `naru.*` verbs and forwards every other method.
//! The plugin id, surface and rpc target always come from the pane's own
//! state, never from a message.

use crate::Main;
use crate::panels::{Shell, dock_tab_style, dock_tab_text, tagged};
use crate::plugins::{
    self, Action, Face, Plugin, ShellKind, Target, error_reply, event_message, ok_reply, valid_id,
};
use crate::serve::Serve;
use crate::theme::{self, tokens};
use crate::whiteboard::{Surface, SurfaceFactory};
use futures::channel::mpsc::{UnboundedSender, unbounded};
use futures::{FutureExt as _, StreamExt as _, select_biased};
use gpui::{
    AnyElement, AnyWeakEntity, App, AppContext as _, Context, Div, EventEmitter, FocusHandle,
    Focusable, Global, InteractiveElement as _, IntoElement, ParentElement as _, Render, Role,
    Stateful, StatefulInteractiveElement as _, Styled as _, Task, WeakEntity, Window, div, px,
};
use gpui_component::dock::{
    BasePanel, DockAreaState, Panel, PanelEvent, PanelId, PanelInfo, PanelState, TitleStyle,
    panel_handle, register_panel,
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::{Duration, Instant};

/// The one panel name every plugin pane is saved under.
pub const PANEL: &str = "PluginPanel";

/// How wide a plugin pane revealed into the right dock starts.
pub const WIDTH: f32 = 640.;

/// What a call may take beyond the manifest's `rpc_timeout_ms` (serve's own
/// timer starts first).
const RPC_SLACK: Duration = Duration::from_secs(5);

/// One open (or closed) plugin pane's state; `Main` holds it by pane key so a
/// panel the dock rebuilds finds it again.
struct PluginPane {
    id: String,
    face: Face,
    /// The web view, made on the first render that needs it.
    view: Option<Box<dyn Surface>>,
    /// Why the view could not be made or loaded.
    view_error: Option<String>,
    /// What the view was last told: shown or hidden.
    visible: bool,
    /// The plugin's `pid` the host document was loaded for.
    loaded: Option<Option<u64>>,
    /// This load's frame key; a message without it is dropped.
    key: String,
    ready: bool,
    /// rpc calls that got an ok reply since the load.
    calls: usize,
    /// The frame's route (`naru.setRoute`, or a `navigate` to its own page).
    route: String,
    /// The theme the frame last had.
    theme: Value,
    /// What the frame says it shows (`naru.setContext`); nothing in the
    /// desktop reads it.
    context: Option<(Option<String>, Option<String>)>,
    /// The last failed action (Restart, Allow, View log).
    error: Option<String>,
    log: Option<String>,
    busy: bool,
    _bridge: Option<Task<()>>,
}

impl PluginPane {
    fn new(id: &str, face: Face) -> Self {
        PluginPane {
            id: id.to_string(),
            face,
            view: None,
            view_error: None,
            visible: false,
            loaded: None,
            key: String::new(),
            ready: false,
            calls: 0,
            route: String::new(),
            theme: Value::Null,
            context: None,
            error: None,
            log: None,
            busy: false,
            _bridge: None,
        }
    }
}

/// `Main`'s plugin state.
#[derive(Default)]
pub(crate) struct Plugins {
    serve: Option<Serve>,
    factory: Option<SurfaceFactory>,
    /// `None` until the first answer: "Loading…", never "not installed".
    list: Option<Vec<Plugin>>,
    list_at: Option<Instant>,
    list_error: Option<String>,
    fast_until: Option<Instant>,
    poke: Option<UnboundedSender<()>>,
    _poll: Option<Task<()>>,
    /// A retry countdown is being repainted each second.
    ticking: bool,
    panes: BTreeMap<String, PluginPane>,
    /// Pane keys the dock holds, the ones in a closed dock, and the shown tab
    /// of their group (`Panel::set_active`).
    docked: HashSet<String>,
    hidden: HashSet<String>,
    active: HashSet<String>,
}

/// What a test reads of a pane.
#[derive(Clone, Debug, PartialEq)]
pub struct PaneInfo {
    pub docked: bool,
    /// The view was last told to show.
    pub visible: bool,
    pub ready: bool,
    pub calls: usize,
    pub route: String,
    pub context: Option<(Option<String>, Option<String>)>,
    pub error: Option<String>,
    pub view_error: Option<String>,
    pub log: Option<String>,
}

/// The panel the dock built last for each pane key.
#[derive(Default)]
struct Slots(HashMap<String, AnyWeakEntity>);

impl Global for Slots {}

fn slot(key: &str, cx: &App) -> Option<PanelId> {
    let weak = cx.try_global::<Slots>()?.0.get(key)?;
    weak.upgrade().map(|e| PanelId::from(e.entity_id()))
}

/// The plugin and surface a dumped panel carries.
fn ident(state: &PanelState) -> Option<(String, Face)> {
    let PanelInfo::Panel(v) = &state.info else {
        return None;
    };
    let id = v.get("id")?.as_str()?;
    let face = Face::parse(v.get("surface")?.as_str()?)?;
    valid_id(id).then(|| (id.to_string(), face))
}

fn collect(state: &PanelState, out: &mut Vec<(String, Face)>) {
    if state.panel_name == PANEL
        && let Some(found) = ident(state)
    {
        out.push(found);
    }
    for child in &state.children {
        collect(child, out);
    }
}

/// Registers the panel a saved dock rebuilds by name.
pub(crate) fn register(cx: &mut App) {
    register_panel(cx, PANEL, |ctx, _, cx| {
        let (id, face) = match ctx.info() {
            PanelInfo::Panel(v) => (
                v.get("id")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                v.get("surface")
                    .and_then(Value::as_str)
                    .and_then(Face::parse)
                    .unwrap_or(Face::Panel),
            ),
            _ => (String::new(), Face::Panel),
        };
        panel_handle(cx.new(|cx| PluginPanel::new(id, face, cx)))
    });
}

/// The dock panel for one plugin surface: it only draws what `Main` holds.
pub struct PluginPanel {
    id: String,
    face: Face,
    main: WeakEntity<Main>,
    focus: FocusHandle,
    /// Whether this is its group's shown tab (`Panel::set_active`).
    active: bool,
}

impl PluginPanel {
    pub fn new(id: String, face: Face, cx: &mut Context<Self>) -> Self {
        let main = cx.global::<Shell>().main.clone();
        if let Some(main) = main.upgrade() {
            cx.observe(&main, |_, _, cx| cx.notify()).detach();
        }
        let weak = cx.weak_entity();
        cx.default_global::<Slots>()
            .0
            .insert(face.pane_key(&id), weak.into());
        PluginPanel {
            id,
            face,
            main,
            focus: cx.focus_handle(),
            active: false,
        }
    }

    fn key(&self) -> String {
        self.face.pane_key(&self.id)
    }
}

impl BasePanel for PluginPanel {
    fn panel_name(&self) -> &'static str {
        PANEL
    }
    fn zoomable(&self, _: &App) -> bool {
        false
    }
    fn set_active(&mut self, active: bool, _: &mut Window, cx: &mut Context<Self>) {
        self.active = active;
        cx.notify();
        // Main learns it a tick later: the dock may be mid-update on Main.
        let (main, key) = (self.main.clone(), self.key());
        cx.spawn(async move |_, cx| {
            main.update(cx, |m, cx| m.set_plugin_active(&key, active, cx))
                .ok();
        })
        .detach();
    }
    fn dump(&self, _: &App) -> PanelState {
        let mut state = PanelState::new(PANEL);
        state.info = PanelInfo::Panel(json!({"id": self.id, "surface": self.face.as_str()}));
        state
    }
}

impl Panel for PluginPanel {
    fn title(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let label = self.main.upgrade().map_or_else(
            || self.id.clone(),
            |m| m.read(cx).plugin_title(&self.id, self.face),
        );
        dock_tab_text(label.into(), self.active, cx)
    }
    fn title_style(&self, cx: &App) -> Option<TitleStyle> {
        dock_tab_style(cx)
    }
}

impl EventEmitter<PanelEvent> for PluginPanel {}

impl Focusable for PluginPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for PluginPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let label = self.main.upgrade().map_or_else(
            || self.id.clone(),
            |m| m.read(cx).plugin_title(&self.id, self.face),
        );
        let content = self
            .main
            .upgrade()
            .map(|main| shell(&self.main, main.read(cx), &self.id, self.face, cx));
        // The panel's body: tagged `dock-panel-plugin-<id>` (a page:
        // `dock-panel-plugin-page-<id>`) so loki and the tests find it.
        tagged(format!("dock-panel-{}", self.face.tag(&self.id)), label)
            .role(Role::Group)
            .size_full()
            .p_2()
            .flex()
            .flex_col()
            .children(content)
    }
}

/// The frame area's accessibility label: the web view's content is not in the
/// AX tree, so a live check reads this instead (`<name>: loading` until the
/// frame says hello, then `<name>: ready, <n> calls answered`).
pub fn frame_label(name: &str, ready: bool, calls: usize) -> String {
    if ready {
        format!("{name}: ready, {calls} calls answered")
    } else {
        format!("{name}: loading")
    }
}

/// A line of text in the shell.
fn line(text: impl Into<gpui::SharedString>, color: gpui::Hsla) -> Div {
    div()
        .text_size(tokens::TEXT_BODY)
        .text_color(color)
        .child(text.into())
}

/// A small tagged button.
fn button(id: String, label: &str, enabled: bool, cx: &App) -> Stateful<Div> {
    theme::button(tagged(id, label.to_string()), false, enabled, cx).child(label.to_string())
}

/// The plugin's shell: the frame area while it runs, the state's own body
/// otherwise. Names and errors come from a manifest and are untrusted: they
/// are drawn as text only.
fn shell(main: &WeakEntity<Main>, state: &Main, id: &str, face: Face, cx: &App) -> AnyElement {
    let p = theme::palette(cx).clone();
    let list = state.plugins.list.as_deref();
    let kind = plugins::shell_kind(list, id, face);
    let plugin = list.and_then(|l| l.iter().find(|x| x.id == id));
    let key = face.pane_key(id);
    let pane = state.plugins.panes.get(&key);
    let mut col = tagged(format!("plugin-shell-{id}"), kind.as_str())
        .role(Role::Group)
        .flex_1()
        .min_h(px(0.))
        .flex()
        .flex_col()
        .gap(tokens::SPACE_0_5);
    match (kind, plugin) {
        (ShellKind::Loading, _) => {
            col = col.child(line("Loading…", p.muted));
            if let Some(why) = &state.plugins.list_error {
                col = col.child(line(why.clone(), p.muted));
            }
        }
        (ShellKind::NotFound, _) | (_, None) => {
            col = col.child(line("This plugin is not installed.", p.muted));
        }
        (ShellKind::Frame, Some(plugin)) => {
            let label = frame_label(
                &plugin.name,
                pane.is_some_and(|pane| pane.ready),
                pane.map_or(0, |pane| pane.calls),
            );
            col = match pane.and_then(|pane| pane.view_error.as_ref()) {
                Some(why) => col.child(line(why.clone(), p.red)),
                None => col.child(
                    tagged(format!("plugin-frame-{id}"), label)
                        .role(Role::Group)
                        .flex_1()
                        .min_h(px(200.))
                        .children(
                            pane.and_then(|pane| pane.view.as_ref())
                                .and_then(|view| view.element()),
                        ),
                ),
            };
        }
        (ShellKind::Restarting, Some(plugin)) => {
            col = col.child(line(format!("{} is restarting…", plugin.name), p.text));
            if plugin.status == "backoff"
                && let Some(retry) = plugin.retry_in_ms
            {
                let elapsed = state
                    .plugins
                    .list_at
                    .map_or(0, |at| at.elapsed().as_millis() as u64);
                col = col.child(line(
                    format!("Retrying in {} s", plugins::retry_seconds(retry, elapsed)),
                    p.muted,
                ));
            }
        }
        (ShellKind::Failed, Some(plugin)) => {
            col = col.child(line(
                format!("{} stopped after repeated crashes", plugin.name),
                p.text,
            ));
            if let Some(why) = &plugin.last_error {
                col = col.child(line(why.clone(), p.muted));
            }
            let busy = pane.is_some_and(|pane| pane.busy);
            let log = pane.and_then(|pane| pane.log.as_ref());
            let (restart, view_log) = (main.clone(), main.clone());
            let (k1, k2) = (key.clone(), key.clone());
            col = col.child(
                div()
                    .flex()
                    .gap(tokens::SPACE_0_5)
                    .child(
                        button(format!("plugin-restart-{id}"), "Restart", !busy, cx).on_click(
                            move |_, _, cx| {
                                restart
                                    .update(cx, |m, cx| m.plugin_act(&k1, Act::Restart, cx))
                                    .ok();
                            },
                        ),
                    )
                    .child(
                        button(
                            format!("plugin-log-{id}"),
                            if log.is_some() {
                                "Hide log"
                            } else {
                                "View log"
                            },
                            true,
                            cx,
                        )
                        .on_click(move |_, _, cx| {
                            view_log
                                .update(cx, |m, cx| m.plugin_act(&k2, Act::Log, cx))
                                .ok();
                        }),
                    ),
            );
            if let Some(log) = log {
                let text = if log.is_empty() {
                    "(the log is empty)"
                } else {
                    log.as_str()
                };
                col = col.child(
                    tagged(format!("plugin-log-text-{id}"), text.to_string())
                        .role(Role::Label)
                        .font_family("monospace")
                        .text_size(tokens::TEXT_XS)
                        .text_color(p.muted)
                        .child(text.to_string()),
                );
            }
        }
        (ShellKind::Approval, Some(plugin)) => {
            let prompt = plugins::approval_prompt(plugin);
            col = col
                .child(line(prompt.name.clone(), p.text_h))
                .child(line(format!("{} {}", prompt.id, prompt.version), p.muted))
                .child(line(format!("Runs: {}", prompt.entry), p.muted))
                .child(line(prompt.intro.clone(), p.text));
            for l in &prompt.lines {
                let flag = if l.high_impact { " (high impact)" } else { "" };
                col = col.child(line(
                    format!("{}{flag}", l.text),
                    if l.high_impact { p.amber } else { p.text },
                ));
            }
            if prompt.lines.is_empty() {
                col = col.child(line("Nothing beyond its own page.", p.muted));
            }
            let busy = pane.is_some_and(|pane| pane.busy);
            let (allow, k) = (main.clone(), key.clone());
            col = col.child(div().flex().child(
                button(format!("plugin-allow-{id}"), "Allow", !busy, cx).on_click(
                    move |_, _, cx| {
                        allow
                            .update(cx, |m, cx| m.plugin_act(&k, Act::Approve, cx))
                            .ok();
                    },
                ),
            ));
        }
        (ShellKind::Reason, Some(plugin)) => {
            let (headline, detail) = plugins::reason_line(plugin, face);
            col = col.child(line(headline, p.text));
            if let Some(detail) = detail {
                col = col.child(line(detail, p.muted));
            }
        }
    }
    if let Some(why) = pane.and_then(|pane| pane.error.as_ref()) {
        col = col.child(
            tagged(format!("plugin-error-{id}"), why.clone())
                .role(Role::Label)
                .text_size(tokens::TEXT_SM)
                .text_color(p.red)
                .child(why.clone()),
        );
    }
    col.into_any_element()
}

/// What a shell's buttons ask serve for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Act {
    Restart,
    Approve,
    Log,
}

impl Main {
    /// Starts the plugin list's poll and hands over the web view factory
    /// (`main.rs` passes `plugins::web_factory(base)`; the tests' a recording
    /// one). Without it a pane shows its shell but never a frame.
    pub fn attach_plugins(
        &mut self,
        serve: Serve,
        factory: SurfaceFactory,
        cx: &mut Context<Self>,
    ) {
        let (poke, mut poked) = unbounded::<()>();
        let p = &mut self.plugins;
        p.serve = Some(serve.clone());
        p.factory = Some(factory);
        p.poke = Some(poke);
        p._poll = Some(cx.spawn(async move |this, cx| {
            loop {
                let ask = serve.clone();
                let got = cx
                    .background_executor()
                    .spawn(async move { ask.get("/api/plugins") })
                    .await;
                let Ok(wait) = this.update(cx, |m, cx| {
                    m.plugins_polled(got, cx);
                    m.plugin_poll_wait()
                }) else {
                    break;
                };
                let timer = cx.background_executor().timer(wait).fuse();
                futures::pin_mut!(timer);
                select_biased! {
                    _ = poked.next() => {}
                    _ = timer => {}
                }
                // One ask answers every poke made while one was in flight.
                while poked.try_recv().is_ok() {}
            }
        }));
    }

    /// Asks `GET /api/plugins` now, and keeps the poll fast for a while.
    pub(crate) fn refresh_plugins(&mut self) {
        self.plugins.fast_until = Some(Instant::now() + plugins::FAST_AFTER_REFRESH);
        if let Some(poke) = &self.plugins.poke {
            let _ = poke.unbounded_send(());
        }
    }

    fn plugin_poll_wait(&self) -> Duration {
        let p = &self.plugins;
        let shown: Vec<&str> = p
            .panes
            .iter()
            .filter(|(k, _)| p.docked.contains(*k) && !p.hidden.contains(*k))
            .map(|(_, pane)| pane.id.as_str())
            .collect();
        let every = plugins::poll_interval(p.list.as_deref(), &shown);
        if p.fast_until.is_some_and(|t| Instant::now() < t) {
            every.min(plugins::POLL_FAST)
        } else {
            every
        }
    }

    /// An answer of the poll: kept as the list; a failure keeps the last list
    /// and records why.
    fn plugins_polled(&mut self, got: Result<Value, String>, cx: &mut Context<Self>) {
        let list = got.and_then(|v| {
            serde_json::from_value::<Vec<Plugin>>(v).map_err(|e| format!("not a plugin list: {e}"))
        });
        let p = &mut self.plugins;
        match list {
            Ok(list) => {
                p.list_error = None;
                p.list_at = Some(Instant::now());
                p.list = Some(list);
            }
            Err(why) => p.list_error = Some(why),
        }
        cx.notify();
    }

    /// The plugin list as last read; `None` before the first answer.
    pub fn plugin_list(&self) -> Option<&[Plugin]> {
        self.plugins.list.as_deref()
    }

    /// A pane's state by key (`plugin:<id>`, `plugin-page:<id>`).
    pub fn plugin_pane(&self, key: &str) -> Option<PaneInfo> {
        let p = &self.plugins;
        let pane = p.panes.get(key)?;
        Some(PaneInfo {
            docked: p.docked.contains(key),
            visible: pane.visible,
            ready: pane.ready,
            calls: pane.calls,
            route: pane.route.clone(),
            context: pane.context.clone(),
            error: pane.error.clone(),
            view_error: pane.view_error.clone(),
            log: pane.log.clone(),
        })
    }

    /// The tab's title: the manifest's for that surface, else the plugin's
    /// name, else the id (before the list arrives, or if it is gone).
    pub(crate) fn plugin_title(&self, id: &str, face: Face) -> String {
        self.plugins
            .list
            .as_deref()
            .and_then(|l| l.iter().find(|p| p.id == id))
            .map_or_else(|| id.to_string(), |p| plugins::title(p, face))
    }

    fn ensure_plugin_pane(&mut self, id: &str, face: Face) -> bool {
        if !valid_id(id) {
            return false;
        }
        self.plugins
            .panes
            .entry(face.pane_key(id))
            .or_insert_with(|| PluginPane::new(id, face));
        true
    }

    /// Reads a dumped dock again for the plugin panes it holds; called with
    /// the dock's other panels whenever it changed.
    pub(crate) fn sync_plugin_docked(&mut self, state: &DockAreaState) {
        let mut docked = Vec::new();
        collect(&state.center, &mut docked);
        let mut hidden = Vec::new();
        let docks = [&state.left_dock, &state.right_dock, &state.bottom_dock];
        for dock in docks.into_iter().flatten() {
            collect(dock.panel(), &mut docked);
            if !dock.open() {
                collect(dock.panel(), &mut hidden);
            }
        }
        let mut arrived = false;
        let keys: HashSet<String> = docked.iter().map(|(id, face)| face.pane_key(id)).collect();
        for (id, face) in &docked {
            self.ensure_plugin_pane(id, *face);
            arrived |= !self.plugins.docked.contains(&face.pane_key(id));
        }
        let p = &mut self.plugins;
        p.hidden = hidden.iter().map(|(id, face)| face.pane_key(id)).collect();
        p.active.retain(|k| keys.contains(k));
        p.docked = keys;
        // A pane just opened wants a fresh list.
        if arrived {
            self.refresh_plugins();
        }
    }

    /// `Panel::set_active` of a plugin pane's panel.
    pub(crate) fn set_plugin_active(&mut self, key: &str, active: bool, cx: &mut Context<Self>) {
        let p = &mut self.plugins;
        let changed = if active {
            p.active.insert(key.to_string())
        } else {
            p.active.remove(key)
        };
        if changed {
            cx.notify();
        }
    }

    /// Adds the pane to the right dock, or selects it where the dock holds it,
    /// and opens the dock it sits in (the `⋯` menu's choice).
    pub(crate) fn reveal_plugin(
        &mut self,
        id: &str,
        face: Face,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.ensure_plugin_pane(id, face) {
            return;
        }
        let key = face.pane_key(id);
        let existing = slot(&key, cx).filter(|_| self.plugins.docked.contains(&key));
        let own = id.to_string();
        self.reveal_in_dock(
            existing,
            move |cx| panel_handle(cx.new(|cx| PluginPanel::new(own, face, cx))),
            WIDTH,
            window,
            cx,
        );
        // The dock's `LayoutChanged` arrives after this update: say so now, or
        // a second reveal adds a twin.
        if self.plugins.docked.insert(key) {
            self.refresh_plugins();
        }
        cx.notify();
    }

    /// The `⋯` menu's plugin rows, after the built-in panels.
    pub(crate) fn plugin_menu_items(&self, cx: &mut Context<Self>) -> Vec<Stateful<Div>> {
        let Some(list) = self.plugins.list.as_deref() else {
            return Vec::new();
        };
        let p = theme::palette(cx).clone();
        let (surface, cyan) = (p.surface, p.cyan);
        plugins::menu_entries(list)
            .into_iter()
            .map(|(id, face, title)| {
                let open = self.plugins.docked.contains(&face.pane_key(&id));
                let label = format!("{title} ({})", if open { "open" } else { "closed" });
                tagged(format!("panels-menu-{}", face.tag(&id)), label)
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
                        this.reveal_plugin(&id, face, window, cx);
                        cx.notify();
                    }))
                    .child(
                        div()
                            .w(px(14.))
                            .text_color(p.cyan)
                            .child(if open { "✓" } else { "" }),
                    )
                    .child(title)
            })
            .collect()
    }

    /// The host document's background: the theme's, so nothing flashes.
    fn plugin_bg(&self) -> String {
        self.plugin_theme()
            .get("--naru-bg")
            .and_then(Value::as_str)
            .unwrap_or("#060a10")
            .to_string()
    }

    /// The `--naru-*` variables of the theme applied now.
    fn plugin_theme(&self) -> serde_json::Map<String, Value> {
        self.applied
            .as_ref()
            .map(|t| plugins::theme_vars(&t.vars))
            .unwrap_or_default()
    }

    /// Makes each pane's web view when it is first needed, (re)loads the host
    /// document and shows or hides the view. Called from `Main`'s render,
    /// which has the window: a native view covers GPUI content in its bounds
    /// and stays where it was put unless hidden, so it shows only while the
    /// pane is running, in the dock, in an open dock, its group's shown tab,
    /// and no overlay (the switcher, the `⋯` menu) is open.
    pub(crate) fn sync_plugin_panes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.plugins.panes.is_empty() {
            return;
        }
        let overlay = self.switcher.is_some() || self.panels_menu;
        let bg = self.plugin_bg();
        let base = self.plugins.serve.as_ref().map(|s| s.base().to_string());
        let factory = self.plugins.factory.clone();
        let keys: Vec<String> = self.plugins.panes.keys().cloned().collect();
        let mut countdown = false;
        for key in keys {
            let p = &self.plugins;
            let (id, face) = {
                let pane = &p.panes[&key];
                (pane.id.clone(), pane.face)
            };
            let kind = plugins::shell_kind(p.list.as_deref(), &id, face);
            let plugin = p
                .list
                .as_deref()
                .and_then(|l| l.iter().find(|x| x.id == id))
                .cloned();
            let on_screen =
                p.docked.contains(&key) && !p.hidden.contains(&key) && p.active.contains(&key);
            countdown |= on_screen && kind == ShellKind::Restarting;
            let want = kind == ShellKind::Frame && on_screen && !overlay;
            let Some(pane) = self.plugins.panes.get_mut(&key) else {
                continue;
            };
            // Leaving `running` forgets the load: it returns to a fresh one.
            if kind != ShellKind::Frame {
                pane.loaded = None;
                pane.ready = false;
            }
            if want
                && pane.view.is_none()
                && pane.view_error.is_none()
                && let Some(factory) = &factory
            {
                match factory(window, cx) {
                    Ok(mut view) => {
                        if let Some(mut messages) = view.messages() {
                            let pane_key = key.clone();
                            pane._bridge = Some(cx.spawn_in(window, async move |this, cx| {
                                while let Some(text) = messages.next().await {
                                    let at = pane_key.clone();
                                    if this
                                        .update_in(cx, |m, window, cx| {
                                            m.plugin_message(&at, &text, window, cx)
                                        })
                                        .is_err()
                                    {
                                        break;
                                    }
                                }
                            }));
                        }
                        pane.view = Some(view);
                    }
                    Err(why) => {
                        eprintln!("naru-desktop: plugin view: {why}");
                        pane.view_error = Some(format!("The plugin view is unavailable: {why}"));
                    }
                }
            }
            let Some(view) = pane.view.as_mut() else {
                continue;
            };
            // `want` implies the plugin is listed; one that left the list
            // still falls through to the hide below.
            if want
                && let Some(plugin) = plugin.as_ref()
                && pane.loaded != Some(plugin.pid)
                && let (Some(base), Some(path)) =
                    (base.as_deref(), plugins::surface_path(plugin, face))
            {
                // A fresh key for every load: a message from the document it
                // replaces no longer passes.
                pane.key = plugins::new_key();
                let src = plugins::frame_src(base, &id, path, &pane.key);
                match view.load_html(&plugins::host_document(&src, &bg), cx) {
                    Ok(()) => {
                        pane.loaded = Some(plugin.pid);
                        pane.ready = false;
                        pane.calls = 0;
                        pane.view_error = None;
                    }
                    Err(why) => {
                        pane.view_error = Some(format!("The plugin could not load: {why}"));
                    }
                }
            }
            if pane.visible != want {
                view.set_visible(want, cx);
                pane.visible = want;
            }
        }
        if countdown {
            self.start_plugin_ticker(cx);
        }
    }

    /// Repaints once a second while a retry countdown is on screen.
    fn start_plugin_ticker(&mut self, cx: &mut Context<Self>) {
        if self.plugins.ticking {
            return;
        }
        self.plugins.ticking = true;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let keep = this.update(cx, |m, cx| {
                    let p = &m.plugins;
                    let keep = p.panes.iter().any(|(k, pane)| {
                        p.docked.contains(k)
                            && !p.hidden.contains(k)
                            && p.active.contains(k)
                            && plugins::shell_kind(p.list.as_deref(), &pane.id, pane.face)
                                == ShellKind::Restarting
                    });
                    if keep {
                        cx.notify();
                    } else {
                        m.plugins.ticking = false;
                    }
                    keep
                });
                if !keep.unwrap_or(false) {
                    break;
                }
            }
        })
        .detach();
    }

    /// Sends `value` to the pane's frame as the reply or event it is.
    fn plugin_post(&mut self, key: &str, value: &Value, cx: &mut Context<Self>) {
        if let Some(view) = self
            .plugins
            .panes
            .get_mut(key)
            .and_then(|pane| pane.view.as_mut())
        {
            view.eval(&format!("window.__naruPost({value})"), cx);
        }
    }

    /// One message the pane's page posted through `window.ipc`: a frame
    /// request with this load's key, or nothing (dropped without a word).
    pub(crate) fn plugin_message(
        &mut self,
        key: &str,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Ok(value) = serde_json::from_str::<Value>(text) else {
            return;
        };
        let Some(pane) = self.plugins.panes.get(key) else {
            return;
        };
        let Some(req) = plugins::parse_frame_message(&value, &pane.key) else {
            return;
        };
        let (id, face, frame_key) = (pane.id.clone(), pane.face, pane.key.clone());
        let reply = match plugins::classify_request(&req) {
            Action::Error { code, message } => Some(error_reply(&req.id, code, &message)),
            Action::Hello => {
                let theme = Value::Object(self.plugin_theme());
                let Some(pane) = self.plugins.panes.get_mut(key) else {
                    return;
                };
                pane.ready = true;
                pane.theme = theme.clone();
                let result = json!({"surface": face.as_str(), "route": pane.route, "theme": theme});
                Some(ok_reply(&req.id, result))
            }
            Action::SetRoute(route) => {
                if let Some(pane) = self.plugins.panes.get_mut(key) {
                    pane.route = route.trim_start_matches('/').to_string();
                }
                Some(ok_reply(&req.id, Value::Null))
            }
            Action::Navigate(hash) => {
                match plugins::navigate_target(&id, &hash) {
                    Target::Own(rest) => {
                        let mut event = None;
                        if let Some(pane) = self.plugins.panes.get_mut(key)
                            && pane.route != rest
                        {
                            pane.route = rest.clone();
                            if pane.ready {
                                event = Some(event_message("route", json!({"route": rest})));
                            }
                        }
                        if let Some(event) = event {
                            self.plugin_post(key, &event, cx);
                        }
                    }
                    Target::App(route) => self.open(route, window, cx),
                    Target::Ignore => {}
                }
                Some(ok_reply(&req.id, Value::Null))
            }
            Action::SetContext { label, detail } => {
                if let Some(pane) = self.plugins.panes.get_mut(key) {
                    pane.context = Some((label, detail));
                }
                Some(ok_reply(&req.id, Value::Null))
            }
            Action::Rpc => {
                self.plugin_rpc(key, &id, face, frame_key, req, cx);
                None
            }
        };
        if let Some(reply) = reply {
            self.plugin_post(key, &reply, cx);
        }
        cx.notify();
    }

    /// Forwards a frame's call to the plugin's `ui.call` through serve, off
    /// the main thread. The target is the pane's own plugin and surface.
    fn plugin_rpc(
        &mut self,
        key: &str,
        id: &str,
        face: Face,
        frame_key: String,
        req: plugins::Request,
        cx: &mut Context<Self>,
    ) {
        let Some(serve) = self.plugins.serve.clone() else {
            let reply = error_reply(&req.id, "unavailable", "Naru serve is not connected");
            return self.plugin_post(key, &reply, cx);
        };
        // The call may legitimately take `rpc_timeout_ms`: serve's own timer
        // runs first, so this one waits a little longer than it.
        let timeout = self
            .plugins
            .list
            .as_deref()
            .and_then(|l| l.iter().find(|p| p.id == id))
            .and_then(|p| p.ui.as_ref())
            .map_or(10_000, |ui| ui.rpc_timeout_ms);
        let timeout = Duration::from_millis(timeout) + RPC_SLACK;
        let path = format!("/api/plugins/{id}/rpc");
        let body = json!({"method": req.method, "params": req.params, "surface": face.as_str()});
        let key = key.to_string();
        cx.spawn(async move |this, cx| {
            let answer = cx
                .background_executor()
                .spawn(async move { serve.post_coded(&path, &body, timeout) })
                .await;
            this.update(cx, |m, cx| {
                m.plugin_rpc_done(&key, &frame_key, &req.id, answer, cx)
            })
            .ok();
        })
        .detach();
    }

    fn plugin_rpc_done(
        &mut self,
        key: &str,
        frame_key: &str,
        id: &Value,
        answer: Result<Value, (String, String)>,
        cx: &mut Context<Self>,
    ) {
        // The frame this was asked by was replaced: nobody is waiting.
        if self
            .plugins
            .panes
            .get(key)
            .is_none_or(|pane| pane.key != frame_key)
        {
            return;
        }
        let reply = match answer {
            Ok(v) => {
                if let Some(pane) = self.plugins.panes.get_mut(key) {
                    pane.calls += 1;
                }
                ok_reply(id, v.get("result").cloned().unwrap_or(Value::Null))
            }
            Err((code, message)) => {
                // The plugin is down: the poll will unmount the frame.
                if code == "unavailable" {
                    self.refresh_plugins();
                }
                error_reply(id, &code, &message)
            }
        };
        self.plugin_post(key, &reply, cx);
        cx.notify();
    }

    /// A theme change reaches every frame that has said hello, as the
    /// `theme` event.
    pub(crate) fn plugins_theme_changed(&mut self, cx: &mut Context<Self>) {
        let theme = Value::Object(self.plugin_theme());
        let keys: Vec<String> = self
            .plugins
            .panes
            .iter()
            .filter(|(_, pane)| pane.ready && pane.theme != theme)
            .map(|(k, _)| k.clone())
            .collect();
        for key in keys {
            if let Some(pane) = self.plugins.panes.get_mut(&key) {
                pane.theme = theme.clone();
            }
            self.plugin_post(&key, &event_message("theme", json!({"vars": theme})), cx);
        }
    }

    /// A shell button: Restart, Allow or View log / Hide log.
    pub(crate) fn plugin_act(&mut self, key: &str, act: Act, cx: &mut Context<Self>) {
        let serve = self.plugins.serve.clone();
        let Some(pane) = self.plugins.panes.get_mut(key) else {
            return;
        };
        if act == Act::Log && pane.log.is_some() {
            pane.log = None;
            return cx.notify();
        }
        let Some(serve) = serve else {
            pane.error = Some("Naru serve is not connected".to_string());
            return cx.notify();
        };
        pane.error = None;
        pane.busy = act != Act::Log;
        let (id, key) = (pane.id.clone(), key.to_string());
        cx.notify();
        cx.spawn(async move |this, cx| {
            let answer = cx
                .background_executor()
                .spawn(async move {
                    match act {
                        Act::Restart => {
                            serve.post(&format!("/api/plugins/{id}/restart"), &json!({}))
                        }
                        Act::Approve => {
                            serve.post(&format!("/api/plugins/{id}/approve"), &json!({}))
                        }
                        Act::Log => serve.get(&format!("/api/plugins/{id}/log?tail=200")),
                    }
                })
                .await;
            this.update(cx, |m, cx| m.plugin_acted(&key, act, answer, cx))
                .ok();
        })
        .detach();
    }

    fn plugin_acted(
        &mut self,
        key: &str,
        act: Act,
        answer: Result<Value, String>,
        cx: &mut Context<Self>,
    ) {
        if let Some(pane) = self.plugins.panes.get_mut(key) {
            pane.busy = false;
            match (&answer, act) {
                (Err(why), _) => pane.error = Some(why.clone()),
                (Ok(v), Act::Log) => {
                    pane.log = Some(
                        v.get("log")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string(),
                    );
                }
                (Ok(_), _) => {}
            }
        }
        if let Ok(v) = answer
            && act == Act::Approve
            && let Ok(record) = serde_json::from_value::<Plugin>(v)
            && let Some(list) = self.plugins.list.as_mut()
            && let Some(at) = list.iter_mut().find(|p| p.id == record.id)
        {
            // The shell moves on without waiting for the next poll.
            *at = record;
            self.plugins.list_at = Some(Instant::now());
        }
        if act != Act::Log {
            self.refresh_plugins();
        }
        cx.notify();
    }
}
