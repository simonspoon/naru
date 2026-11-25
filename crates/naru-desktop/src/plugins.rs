//! Plugins in the native app (task 3029, `docs/plugins.md`): the pure half, a
//! port of `frontend/src/plugins.ts` and `pluginRoute.ts`. `GET /api/plugins`
//! is mapped to what a panel's shell shows, the approval prompt, and the frame
//! bridge's message rules (`src/core/plugins/sdk.js` is the contract), so the
//! panel (`plugin_panes.rs`) stays thin and none of this needs a window.
//!
//! Every string a plugin supplies (name, titles, `last_error`) is data: the
//! panel draws it as text, and the host document below never holds one except
//! as an escaped attribute.

use crate::route;
use crate::whiteboard::{Surface, SurfaceFactory};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::rc::Rc;
use std::time::Duration;

// ---- the list ------------------------------------------------------------

/// A manifest's `ui.page` or `ui.panel`.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(default)]
pub struct UiEntry {
    pub title: String,
    pub path: String,
    pub nav: bool,
}

impl Default for UiEntry {
    fn default() -> Self {
        UiEntry {
            title: String::new(),
            path: String::new(),
            nav: true,
        }
    }
}

/// A manifest's `ui` section.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(default)]
pub struct Ui {
    pub dir: String,
    pub page: Option<UiEntry>,
    pub panel: Option<UiEntry>,
    pub rpc_timeout_ms: u64,
}

impl Default for Ui {
    fn default() -> Self {
        Ui {
            dir: String::new(),
            page: None,
            panel: None,
            rpc_timeout_ms: 10_000,
        }
    }
}

/// One plugin as `GET /api/plugins` reports it (`PluginStatus`), read
/// leniently: a field this build does not know is ignored, a missing one is
/// its default, and `status` stays text so a state a newer serve adds does not
/// fail the list (it shows as a reason line).
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Plugin {
    pub id: String,
    pub name: String,
    pub version: String,
    pub status: String,
    pub pid: Option<u64>,
    pub retry_in_ms: Option<u64>,
    pub last_error: Option<String>,
    pub entry: Vec<String>,
    pub ui: Option<Ui>,
    pub permissions: Vec<String>,
    pub approved_permissions: Vec<String>,
    pub new_permissions: Vec<String>,
}

/// Which of a plugin's surfaces a pane shows. The desktop has no page router
/// for plugins, so a page is a dock panel too.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Face {
    Page,
    Panel,
}

impl Face {
    /// What the frame's `hello` and the rpc route are told.
    pub fn as_str(self) -> &'static str {
        match self {
            Face::Page => "page",
            Face::Panel => "panel",
        }
    }

    pub fn parse(text: &str) -> Option<Face> {
        match text {
            "page" => Some(Face::Page),
            "panel" => Some(Face::Panel),
            _ => None,
        }
    }

    /// The pane's key: the web's `plugin:<id>` for a panel, `plugin-page:<id>`
    /// for a page.
    pub fn pane_key(self, id: &str) -> String {
        match self {
            Face::Panel => format!("plugin:{id}"),
            Face::Page => format!("plugin-page:{id}"),
        }
    }

    /// What the panel's body and the `⋯` menu item carry: the key with its
    /// colon a dash (`plugin-<id>`, `plugin-page-<id>`).
    pub fn tag(self, id: &str) -> String {
        self.pane_key(id).replace(':', "-")
    }
}

/// A manifest id: `[a-z][a-z0-9-]{1,31}`.
pub fn valid_id(id: &str) -> bool {
    let b = id.as_bytes();
    (2..=32).contains(&b.len())
        && b[0].is_ascii_lowercase()
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
}

/// The file a surface loads: the page's or the panel's path.
pub fn surface_path(p: &Plugin, face: Face) -> Option<&str> {
    let ui = p.ui.as_ref()?;
    let entry = match face {
        Face::Panel => ui.panel.as_ref(),
        Face::Page => ui.page.as_ref(),
    };
    entry.map(|e| e.path.as_str())
}

/// The tab's title: the manifest's for that surface, else the plugin's name.
pub fn title(p: &Plugin, face: Face) -> String {
    let entry = p.ui.as_ref().and_then(|ui| match face {
        Face::Panel => ui.panel.as_ref(),
        Face::Page => ui.page.as_ref(),
    });
    match entry.map(|e| e.title.as_str()) {
        Some(t) if !t.is_empty() => t.to_string(),
        _ => p.name.clone(),
    }
}

/// The plugins' surfaces for the `⋯` menu, in plugin-name order, a panel
/// before a page: (plugin id, face, title).
pub fn menu_entries(list: &[Plugin]) -> Vec<(String, Face, String)> {
    let mut sorted: Vec<&Plugin> = list.iter().filter(|p| valid_id(&p.id)).collect();
    // The web's `localeCompare`, near enough: case-blind first.
    sorted.sort_by_key(|p| (p.name.to_lowercase(), p.name.clone(), p.id.clone()));
    let mut out = Vec::new();
    for p in sorted {
        for face in [Face::Panel, Face::Page] {
            if surface_path(p, face).is_some() {
                out.push((p.id.clone(), face, title(p, face)));
            }
        }
    }
    out
}

// ---- polling -------------------------------------------------------------

pub const POLL_FAST: Duration = Duration::from_secs(2);
pub const POLL_SLOW: Duration = Duration::from_secs(20);
/// After a refresh the poll stays fast this long: a call can find the plugin
/// down a moment before the host reports it.
pub const FAST_AFTER_REFRESH: Duration = Duration::from_secs(10);

/// How long to wait before asking again: fast while a plugin being shown is
/// not `running` or any plugin is mid-start, slow otherwise (and with no
/// answer yet: nothing is shown for it).
pub fn poll_interval(list: Option<&[Plugin]>, shown: &[&str]) -> Duration {
    let Some(list) = list else {
        return POLL_SLOW;
    };
    let waiting = list.iter().any(|p| {
        p.status == "starting"
            || p.status == "backoff"
            || (shown.contains(&p.id.as_str()) && p.status != "running")
    });
    if waiting { POLL_FAST } else { POLL_SLOW }
}

/// Whole seconds left of a retry countdown, `elapsed_ms` after the poll that
/// reported `retry_ms`; never negative.
pub fn retry_seconds(retry_ms: u64, elapsed_ms: u64) -> u64 {
    retry_ms.saturating_sub(elapsed_ms).div_ceil(1000)
}

// ---- the shell -----------------------------------------------------------

/// The plain words for a status; one this build does not know is shown as sent.
pub fn status_text(status: &str) -> String {
    match status {
        "invalid" => "invalid",
        "incompatible" => "incompatible with this Naru",
        "disabled" => "disabled",
        "needs_approval" => "waiting for approval",
        "unavailable" => "unavailable",
        "starting" => "starting",
        "running" => "running",
        "backoff" => "restarting",
        "failed" => "stopped after repeated crashes",
        "not_running" => "not running",
        other => other,
    }
    .to_string()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShellKind {
    Loading,
    NotFound,
    Frame,
    Restarting,
    Failed,
    Approval,
    Reason,
}

impl ShellKind {
    /// The shell's accessibility label.
    pub fn as_str(self) -> &'static str {
        match self {
            ShellKind::Loading => "loading",
            ShellKind::NotFound => "not-found",
            ShellKind::Frame => "frame",
            ShellKind::Restarting => "restarting",
            ShellKind::Failed => "failed",
            ShellKind::Approval => "approval",
            ShellKind::Reason => "reason",
        }
    }
}

/// What a shell shows for `id` on `face`. `list` `None` is "no answer yet",
/// never "not found". A running plugin without that surface is a reason line.
pub fn shell_kind(list: Option<&[Plugin]>, id: &str, face: Face) -> ShellKind {
    let Some(list) = list else {
        return ShellKind::Loading;
    };
    let Some(p) = list.iter().find(|p| p.id == id) else {
        return ShellKind::NotFound;
    };
    match p.status.as_str() {
        "running" if surface_path(p, face).is_none() => ShellKind::Reason,
        "running" => ShellKind::Frame,
        "starting" | "backoff" => ShellKind::Restarting,
        "failed" => ShellKind::Failed,
        "needs_approval" => ShellKind::Approval,
        _ => ShellKind::Reason,
    }
}

/// The headline of a `reason` shell, and the manifest's reason under it.
pub fn reason_line(p: &Plugin, face: Face) -> (String, Option<String>) {
    if p.status == "running" {
        return (format!("{} has no {}.", p.name, face.as_str()), None);
    }
    (
        format!("{} is {}.", p.name, status_text(&p.status)),
        p.last_error.clone(),
    )
}

// ---- approval ------------------------------------------------------------

const PERMISSION_TEXT: [(&str, &str); 12] = [
    (
        "cc.read",
        "Read Claude Code telemetry, including session prompts and paths",
    ),
    ("cc.assign", "Attribute Claude Code sessions to projects"),
    (
        "projects.read",
        "Read your projects, including their folders",
    ),
    ("tasks.read", "Read tasks and their notes"),
    ("tasks.write", "Create, change and delete tasks"),
    ("kb.read", "Read knowledge base notes"),
    ("kb.write", "Write and merge knowledge base notes"),
    ("llm.run", "Run Claude jobs through Naru"),
    ("agents.read", "Read the agent list, feeds and transcripts"),
    ("agents.control", "Start, stop and message agents"),
    (
        "pty.spawn",
        "Open a shell in your workspace or a project folder (runs code)",
    ),
    ("fs.project", "Read and write files inside your projects"),
];

const HIGH_IMPACT: [&str; 4] = ["pty.spawn", "fs.project", "agents.control", "llm.run"];

/// The doc's high-impact set: those four and every `*.write`. A permission
/// this build does not know is treated as high impact.
pub fn is_high_impact(permission: &str) -> bool {
    HIGH_IMPACT.contains(&permission)
        || permission.ends_with(".write")
        || !PERMISSION_TEXT.iter().any(|(p, _)| *p == permission)
}

#[derive(Clone, Debug, PartialEq)]
pub struct PermissionLine {
    pub permission: String,
    pub text: String,
    pub high_impact: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Prompt {
    pub name: String,
    pub id: String,
    pub version: String,
    pub entry: String,
    /// An upgrade asking for more than was approved: only the new ones show.
    pub upgrade: bool,
    pub intro: String,
    pub lines: Vec<PermissionLine>,
}

pub fn approval_prompt(p: &Plugin) -> Prompt {
    let upgrade = !p.approved_permissions.is_empty() && !p.new_permissions.is_empty();
    let perms = if upgrade {
        &p.new_permissions
    } else {
        &p.permissions
    };
    Prompt {
        name: p.name.clone(),
        id: p.id.clone(),
        version: p.version.clone(),
        entry: p.entry.join(" "),
        upgrade,
        intro: if upgrade {
            format!("{} also wants to:", p.name)
        } else {
            format!("{} asks to:", p.name)
        },
        lines: perms
            .iter()
            .map(|permission| PermissionLine {
                permission: permission.clone(),
                text: PERMISSION_TEXT
                    .iter()
                    .find(|(k, _)| k == permission)
                    .map_or_else(
                        || format!("Use the {permission} capability"),
                        |(_, t)| (*t).to_string(),
                    ),
                high_impact: is_high_impact(permission),
            })
            .collect(),
    }
}

// ---- the frame bridge ----------------------------------------------------
//
// Frame to page: `{naru: 2, k, id, method, params?}`. Page to frame:
// `{naru: 2, id, result}`, `{naru: 2, id, error: {code, message}}` and the
// unsolicited `{naru: 2, event, data}`. A method starting `naru.` is the
// page's own; everything else is forwarded to the plugin's `ui.call`. Rust is
// the page here: it implements exactly this protocol and nothing more.

const METHOD_MAX: usize = 200;
const ROUTE_MAX: usize = 1024;
const CONTEXT_MAX: usize = 200;

/// A frame's request, its `id` a JSON string or number.
#[derive(Clone, Debug, PartialEq)]
pub struct Request {
    pub id: Value,
    pub method: String,
    pub params: Value,
}

/// A frame's message as a request, or `None` for anything else. `key` is the
/// per-load key: a document the frame navigated to does not hold it.
pub fn parse_frame_message(data: &Value, key: &str) -> Option<Request> {
    let d = data.as_object()?;
    if d.get("naru").and_then(Value::as_f64) != Some(2.0)
        || d.get("k").and_then(Value::as_str) != Some(key)
    {
        return None;
    }
    let method = d.get("method")?.as_str()?;
    if method.is_empty() || method.encode_utf16().count() > METHOD_MAX {
        return None;
    }
    let id = d.get("id")?;
    if !(id.is_string() || id.is_number()) {
        return None;
    }
    Some(Request {
        id: id.clone(),
        method: method.to_string(),
        params: d.get("params").cloned().unwrap_or(Value::Null),
    })
}

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Hello,
    SetRoute(String),
    Navigate(String),
    SetContext {
        label: Option<String>,
        detail: Option<String>,
    },
    Rpc,
    Error {
        code: &'static str,
        message: String,
    },
}

fn usage(message: &str) -> Action {
    Action::Error {
        code: "usage",
        message: message.to_string(),
    }
}

/// `Some(None)` for absent or null, `Some(Some(text))` clamped, `None` for
/// anything else.
fn opt_text(v: Option<&Value>) -> Option<Option<String>> {
    match v {
        None | Some(Value::Null) => Some(None),
        Some(Value::String(s)) => Some(Some(s.chars().take(CONTEXT_MAX).collect())),
        Some(_) => None,
    }
}

/// What the page does for a request: one of its own `naru.*` verbs with its
/// params checked, an rpc forward, or a refusal.
pub fn classify_request(req: &Request) -> Action {
    if !req.method.starts_with("naru.") {
        return Action::Rpc;
    }
    let params = req.params.as_object();
    match req.method.as_str() {
        "naru.hello" => Action::Hello,
        "naru.setRoute" => match params.and_then(|p| p.get("route")).and_then(Value::as_str) {
            Some(route) if route.encode_utf16().count() <= ROUTE_MAX => {
                Action::SetRoute(route.to_string())
            }
            _ => usage("route must be a string"),
        },
        "naru.navigate" => match params.and_then(|p| p.get("hash")).and_then(Value::as_str) {
            Some(hash) if hash.starts_with("#/") && hash.encode_utf16().count() <= ROUTE_MAX => {
                Action::Navigate(hash.to_string())
            }
            _ => usage("hash must be a string starting with #/"),
        },
        "naru.setContext" => {
            let get = |k: &str| opt_text(params.and_then(|p| p.get(k)));
            match (get("label"), get("detail")) {
                (Some(label), Some(detail)) => Action::SetContext { label, detail },
                _ => usage("label and detail must be strings"),
            }
        }
        other => usage(&format!("unknown method {other}")),
    }
}

pub fn ok_reply(id: &Value, result: Value) -> Value {
    json!({"naru": 2, "id": id, "result": result})
}

pub fn error_reply(id: &Value, code: &str, message: &str) -> Value {
    json!({"naru": 2, "id": id, "error": {"code": code, "message": message}})
}

/// `route` or `theme`, pushed to a frame that has said hello.
pub fn event_message(event: &str, data: Value) -> Value {
    json!({"naru": 2, "event": event, "data": data})
}

// ---- navigation ----------------------------------------------------------

/// What `naru.navigate {hash}` means here.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    /// The plugin's own route (`#/p/<own id>[/<rest>]`), percent-decoded.
    Own(String),
    /// A route of the app itself.
    App(String),
    Ignore,
}

/// `decodeRoute`: each segment percent-decoded; one that is not valid
/// percent-encoding is kept as written.
fn decode_route(raw: &str) -> String {
    raw.split('/')
        .map(|seg| decode_segment(seg).unwrap_or_else(|| seg.to_string()))
        .collect::<Vec<_>>()
        .join("/")
}

fn decode_segment(seg: &str) -> Option<String> {
    let b = seg.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let hex = seg.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Where a `naru.navigate` hash (it starts with `#/`) goes: the plugin's own
/// route, a route the desktop has a screen for, or nowhere.
pub fn navigate_target(own_id: &str, hash: &str) -> Target {
    let Some(path) = hash.strip_prefix("#/") else {
        return Target::Ignore;
    };
    let own = format!("p/{own_id}");
    if path == own {
        return Target::Own(String::new());
    }
    if let Some(rest) = path.strip_prefix(&format!("{own}/")) {
        return Target::Own(decode_route(rest));
    }
    // A known route is one `effective` keeps (project ids are trusted until
    // the list is read, which only the screen's own fallback checks).
    if !path.is_empty() && route::effective(path, None) == path {
        return Target::App(path.to_string());
    }
    Target::Ignore
}

// ---- the web view --------------------------------------------------------

/// Whether the plugin web view may navigate to `url`: `about:blank` /
/// `about:srcdoc`, or a plugin's UI file under `base`
/// (`<base>/plugins/<id>/ui/<path>`, the id a manifest id, no dot segments,
/// escapes or backslashes; a query or fragment is fine). The sandboxed frame
/// cannot send the view, or itself, anywhere else (wry's handler is given only
/// the URL, so it covers subframes too).
pub fn navigation_allowed(base: &str, url: &str) -> bool {
    if url == "about:blank" || url == "about:srcdoc" {
        return true;
    }
    let prefix = format!("{}/plugins/", base.trim_end_matches('/'));
    let Some(rest) = url.strip_prefix(&prefix) else {
        return false;
    };
    let path = rest.split(['?', '#']).next().unwrap_or_default();
    let mut parts = path.split('/');
    let id_ok = parts.next().is_some_and(valid_id);
    let ui_ok = parts.next() == Some("ui");
    id_ok && ui_ok && parts.all(|p| p != ".." && p != "." && !p.contains(['%', '\\']))
}

/// `encodeURIComponent` for one path segment.
fn encode_segment(seg: &str) -> String {
    let mut out = String::new();
    for b in seg.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// The frame's `src`: a file under the plugin's `ui.dir`, the per-load key in
/// the fragment (never sent to the server).
pub fn frame_src(base: &str, id: &str, path: &str, key: &str) -> String {
    let file = path
        .split('/')
        .filter(|s| !s.is_empty())
        .map(encode_segment)
        .collect::<Vec<_>>()
        .join("/");
    format!(
        "{}/plugins/{id}/ui/{file}#k={key}",
        base.trim_end_matches('/')
    )
}

/// A fresh frame key: 128 random bits (std's per-process random hasher keys).
pub fn new_key() -> String {
    use std::hash::{BuildHasher, Hasher};
    let part = || {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u128(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos()),
        );
        h.finish()
    };
    format!("{:016x}{:016x}", part(), part())
}

fn attr_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// The page the web view shows: the plugin's sandboxed frame, full size, and a
/// relay. A message from the frame (and only the frame: `e.source`) goes to
/// the native side as JSON through `window.ipc`; `window.__naruPost` is how
/// the native side answers the frame. The body is the theme's background so
/// nothing flashes white.
pub fn host_document(frame_src: &str, bg: &str) -> String {
    let safe_bg = bg
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || " #(),.%".contains(c));
    let bg = if safe_bg && !bg.is_empty() {
        bg
    } else {
        "#060a10"
    };
    format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><style>\
html,body{{margin:0;height:100%;overflow:hidden;background:{bg}}}\
iframe{{display:block;border:0;width:100%;height:100%;background:transparent}}\
</style></head><body>\
<iframe id=\"f\" sandbox=\"allow-scripts\" src=\"{src}\"></iframe>\
<script>(function(){{var f=document.getElementById('f');\
window.addEventListener('message',function(e){{if(e.source!==f.contentWindow)return;\
try{{window.ipc.postMessage(JSON.stringify(e.data))}}catch(x){{}}}});\
window.__naruPost=function(m){{if(f.contentWindow)f.contentWindow.postMessage(m,'*')}};\
}})();</script></body></html>",
        src = attr_escape(frame_src)
    )
}

// ---- the theme -----------------------------------------------------------

/// `--x-rgb: 6, 10, 16` as `rgb(6, 10, 16)`; absent or empty is `None`.
fn rgb(vars: &BTreeMap<String, String>, name: &str) -> Option<String> {
    let v = vars.get(name)?.trim();
    (!v.is_empty()).then(|| format!("rgb({v})"))
}

/// The `--naru-*` map for the active theme (`boardTheme.ts::boardThemeVars`,
/// read from the resolved theme's variables); a variable the theme leaves
/// unset is omitted so the frame's own fallback applies.
pub fn theme_vars(vars: &BTreeMap<String, String>) -> Map<String, Value> {
    let plain = |name: &str| {
        vars.get(name)
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
    };
    let scheme = vars
        .get("color-scheme")
        .map_or_else(String::new, |s| s.to_lowercase());
    let scheme = if scheme.contains("light") && !scheme.contains("dark") {
        "light"
    } else {
        "dark"
    };
    let all = [
        ("--naru-bg", rgb(vars, "--bg-rgb")),
        ("--naru-fg", rgb(vars, "--text-rgb")),
        ("--naru-muted", rgb(vars, "--muted-rgb")),
        ("--naru-surface", plain("--panel")),
        ("--naru-raised", plain("--panel-raised")),
        (
            "--naru-ring",
            plain("--edge-rgb").map(|e| format!("rgba({e}, 0.35)")),
        ),
        ("--naru-accent", rgb(vars, "--cyan-rgb")),
        ("--naru-accent-2", rgb(vars, "--violet-rgb")),
        ("--naru-good", rgb(vars, "--green-rgb")),
        ("--naru-warn", rgb(vars, "--amber-rgb")),
        ("--naru-bad", rgb(vars, "--red-rgb")),
        ("--naru-color-scheme", Some(scheme.to_string())),
    ];
    all.into_iter()
        .filter_map(|(k, v)| v.map(|v| (k.to_string(), Value::String(v))))
        .collect()
}

/// The real web view for the app (`main.rs`): one per open plugin pane, its
/// navigation confined by [`navigation_allowed`] and every IPC body from the
/// page sent to [`Surface::messages`]. WKWebView exposes
/// `webkit.messageHandlers.ipc` to subframes too, so the sandboxed frame can
/// post to the IPC directly; that is acceptable only because the native
/// bridge implements exactly the frame protocol above, key check included,
/// takes the plugin, surface and rpc target from the pane's own state, and
/// nothing a message says.
pub fn web_factory(base: &str) -> SurfaceFactory {
    use gpui::AppContext as _;
    let base = base.trim_end_matches('/').to_string();
    Rc::new(move |window, cx| {
        let base = base.clone();
        let (loaded, loads) = futures::channel::mpsc::unbounded();
        let (posted, messages) = futures::channel::mpsc::unbounded();
        let builder = wry::WebViewBuilder::new()
            .with_url("about:blank")
            .with_navigation_handler(move |url| navigation_allowed(&base, &url))
            .with_on_page_load_handler(move |event, url| {
                if matches!(event, wry::PageLoadEvent::Finished) {
                    let _ = loaded.unbounded_send(url);
                }
            })
            .with_ipc_handler(move |req| {
                let _ = posted.unbounded_send(req.body().clone());
            });
        let web = gpui_webview::WebView::build(builder, window, cx).map_err(|e| e.to_string())?;
        Ok(Box::new(crate::whiteboard::Web(
            cx.new(|_| web),
            Some(loads),
            Some(messages),
        )) as Box<dyn Surface>)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plug(id: &str) -> Plugin {
        Plugin {
            id: id.into(),
            name: id.into(),
            version: "1.0.0".into(),
            status: "running".into(),
            pid: Some(1),
            entry: vec!["/bin/p".into(), "--x".into()],
            ui: Some(Ui {
                dir: "ui".into(),
                page: Some(UiEntry {
                    title: format!("{id} page"),
                    path: "index.html".into(),
                    nav: true,
                }),
                panel: None,
                rpc_timeout_ms: 10_000,
            }),
            permissions: vec!["cc.read".into()],
            approved_permissions: vec!["cc.read".into()],
            ..Plugin::default()
        }
    }

    fn with_status(id: &str, status: &str) -> Plugin {
        Plugin {
            status: status.into(),
            ..plug(id)
        }
    }

    #[test]
    fn a_record_reads_leniently() {
        let p: Plugin = serde_json::from_value(json!({
            "id": "echo", "name": "Echo", "version": "1", "status": "something_new",
            "pid": null, "retry_in_ms": 4000, "last_error": null, "approved": "bundled",
            "bundled": true, "entry": ["a"], "future_field": 1,
            "ui": {"dir": "ui", "page": {"title": "T", "path": "i.html"}, "panel": null}
        }))
        .unwrap();
        assert_eq!(p.status, "something_new");
        assert_eq!(p.retry_in_ms, Some(4000));
        let ui = p.ui.unwrap();
        assert_eq!(ui.rpc_timeout_ms, 10_000);
        assert!(ui.page.unwrap().nav, "nav defaults to true");
        // Missing everything: still a record.
        let bare: Plugin = serde_json::from_value(json!({"id": "x"})).unwrap();
        assert_eq!(bare.id, "x");
        assert!(bare.ui.is_none());
        assert_eq!(
            shell_kind(Some(&[with_status("a", "something_new")]), "a", Face::Page),
            ShellKind::Reason
        );
        assert_eq!(
            reason_line(&with_status("a", "something_new"), Face::Page).0,
            "a is something_new."
        );
    }

    #[test]
    fn keys_and_tags_follow_the_web_ids() {
        assert_eq!(Face::Panel.pane_key("echo"), "plugin:echo");
        assert_eq!(Face::Page.pane_key("echo"), "plugin-page:echo");
        assert_eq!(Face::Panel.tag("echo"), "plugin-echo");
        assert_eq!(Face::Page.tag("echo"), "plugin-page-echo");
        for ok in ["cc", "cc-dashboard", "a1"] {
            assert!(valid_id(ok), "{ok}");
        }
        for bad in ["", "a", "A1", "1a", "a b", "a/b", "a.b", &"a".repeat(33)] {
            assert!(!valid_id(bad), "{bad}");
        }
    }

    #[test]
    fn the_menu_lists_surfaces_in_plugin_name_order_panel_first() {
        let mut zed = plug("zed");
        zed.name = "Zed".into();
        let mut both = plug("alpha");
        both.ui.as_mut().unwrap().panel = Some(UiEntry {
            title: "Alpha panel".into(),
            path: "p.html".into(),
            nav: true,
        });
        let mut none = plug("none");
        none.ui = None;
        let rows = menu_entries(&[zed, none, both]);
        assert_eq!(
            rows,
            vec![
                ("alpha".to_string(), Face::Panel, "Alpha panel".to_string()),
                ("alpha".to_string(), Face::Page, "alpha page".to_string()),
                ("zed".to_string(), Face::Page, "zed page".to_string()),
            ]
        );
        // No title: the plugin's name.
        let mut p = plug("x");
        p.ui.as_mut().unwrap().page.as_mut().unwrap().title.clear();
        assert_eq!(title(&p, Face::Page), "x");
    }

    #[test]
    fn shell_kind_maps_each_status() {
        let kind = |s: &str| shell_kind(Some(&[with_status("a", s)]), "a", Face::Page);
        assert_eq!(shell_kind(None, "a", Face::Page), ShellKind::Loading);
        assert_eq!(
            shell_kind(Some(&[plug("a")]), "b", Face::Page),
            ShellKind::NotFound
        );
        assert_eq!(kind("running"), ShellKind::Frame);
        assert_eq!(kind("starting"), ShellKind::Restarting);
        assert_eq!(kind("backoff"), ShellKind::Restarting);
        assert_eq!(kind("failed"), ShellKind::Failed);
        assert_eq!(kind("needs_approval"), ShellKind::Approval);
        for s in [
            "disabled",
            "invalid",
            "incompatible",
            "unavailable",
            "not_running",
        ] {
            assert_eq!(kind(s), ShellKind::Reason, "{s}");
        }
        // A running plugin without that surface is a reason line.
        assert_eq!(
            shell_kind(Some(&[plug("a")]), "a", Face::Panel),
            ShellKind::Reason
        );
        assert_eq!(reason_line(&plug("a"), Face::Panel).0, "a has no panel.");
    }

    #[test]
    fn a_reason_names_the_state_and_carries_the_manifest_reason() {
        let mut p = with_status("a", "invalid");
        p.name = "Alpha".into();
        p.last_error = Some("bad entry".into());
        assert_eq!(
            reason_line(&p, Face::Page),
            (
                "Alpha is invalid.".to_string(),
                Some("bad entry".to_string())
            )
        );
        p.status = "disabled".into();
        p.last_error = None;
        assert_eq!(reason_line(&p, Face::Page).0, "Alpha is disabled.");
    }

    #[test]
    fn the_prompt_lists_every_permission_or_only_the_new_ones() {
        let mut p = plug("echo");
        p.name = "Echo".into();
        p.status = "needs_approval".into();
        p.permissions = vec![
            "projects.read".into(),
            "tasks.write".into(),
            "pty.spawn".into(),
        ];
        p.approved_permissions = vec![];
        p.new_permissions = p.permissions.clone();
        let a = approval_prompt(&p);
        assert_eq!(
            (a.name.as_str(), a.id.as_str(), a.version.as_str()),
            ("Echo", "echo", "1.0.0")
        );
        assert_eq!(a.entry, "/bin/p --x");
        assert!(!a.upgrade);
        assert_eq!(a.intro, "Echo asks to:");
        let lines: Vec<_> = a
            .lines
            .iter()
            .map(|l| (l.permission.as_str(), l.high_impact))
            .collect();
        assert_eq!(
            lines,
            [
                ("projects.read", false),
                ("tasks.write", true),
                ("pty.spawn", true)
            ]
        );
        assert!(a.lines.iter().all(|l| !l.text.is_empty()));

        p.permissions = vec!["cc.read".into(), "fs.project".into()];
        p.approved_permissions = vec!["cc.read".into()];
        p.new_permissions = vec!["fs.project".into()];
        let a = approval_prompt(&p);
        assert!(a.upgrade);
        assert_eq!(a.intro, "Echo also wants to:");
        assert_eq!(a.lines.len(), 1);
        assert_eq!(a.lines[0].permission, "fs.project");
        // A permission this build does not know still reads as a line.
        p.new_permissions = vec!["future.thing".into()];
        assert_eq!(
            approval_prompt(&p).lines[0].text,
            "Use the future.thing capability"
        );
    }

    #[test]
    fn high_impact_is_the_four_named_every_write_and_anything_unknown() {
        for p in [
            "pty.spawn",
            "fs.project",
            "agents.control",
            "llm.run",
            "kb.write",
            "tasks.write",
            "future.thing",
        ] {
            assert!(is_high_impact(p), "{p}");
        }
        for p in [
            "cc.read",
            "projects.read",
            "tasks.read",
            "kb.read",
            "agents.read",
        ] {
            assert!(!is_high_impact(p), "{p}");
        }
    }

    #[test]
    fn the_poll_is_fast_only_while_something_waits() {
        let some = |l: &[Plugin], shown: &[&str]| poll_interval(Some(l), shown);
        assert_eq!(poll_interval(None, &["a"]), POLL_SLOW);
        assert_eq!(some(&[], &[]), POLL_SLOW);
        assert_eq!(some(&[plug("a")], &["a"]), POLL_SLOW);
        assert_eq!(
            some(&[with_status("a", "needs_approval")], &["a"]),
            POLL_FAST
        );
        assert_eq!(some(&[with_status("a", "failed")], &["a"]), POLL_FAST);
        assert_eq!(some(&[with_status("a", "disabled")], &[]), POLL_SLOW);
        assert_eq!(some(&[with_status("a", "starting")], &[]), POLL_FAST);
    }

    #[test]
    fn the_retry_countdown_stops_at_zero() {
        assert_eq!(retry_seconds(4000, 0), 4);
        assert_eq!(retry_seconds(4000, 1500), 3);
        assert_eq!(retry_seconds(4000, 9000), 0);
    }

    fn msg(v: Value) -> Value {
        let mut base =
            json!({"naru": 2, "k": "key", "id": 1, "method": "cc.dashboard", "params": {"a": 1}});
        for (k, v) in v.as_object().unwrap() {
            base[k] = v.clone();
        }
        base
    }

    #[test]
    fn a_frame_message_needs_the_version_the_key_and_the_shape() {
        let ok = msg(json!({}));
        let r = parse_frame_message(&ok, "key").unwrap();
        assert_eq!(r.id, json!(1));
        assert_eq!(r.method, "cc.dashboard");
        assert_eq!(r.params, json!({"a": 1}));
        let s = parse_frame_message(&msg(json!({"id": "x", "params": null})), "key").unwrap();
        assert_eq!((s.id, s.params), (json!("x"), Value::Null));
        for bad in [
            msg(json!({"naru": 1})),
            msg(json!({"naru": "2"})),
            msg(json!({"k": "other"})),
            msg(json!({"k": null})),
            msg(json!({"id": null})),
            msg(json!({"id": {}})),
            msg(json!({"method": ""})),
            msg(json!({"method": 5})),
            msg(json!({"method": "x".repeat(201)})),
            json!({"naru": 2, "id": 1, "result": 1}),
            json!(null),
            json!("naru"),
            // A custom panel (naru 1) and a board message are never ours.
            json!({"naru": 1, "k": "key", "id": 1, "method": "m"}),
            json!({"naru": "board-theme", "vars": {}}),
        ] {
            assert!(parse_frame_message(&bad, "key").is_none(), "{bad}");
        }
        // A missing key in the message is refused too.
        let mut no_key = ok;
        no_key.as_object_mut().unwrap().remove("k");
        assert!(parse_frame_message(&no_key, "key").is_none());
    }

    fn req(method: &str, params: Value) -> Request {
        Request {
            id: json!(1),
            method: method.into(),
            params,
        }
    }

    fn is_usage(a: Action) -> bool {
        matches!(a, Action::Error { code: "usage", .. })
    }

    #[test]
    fn a_request_is_forwarded_or_one_of_the_pages_own_verbs() {
        assert_eq!(
            classify_request(&req("cc.dashboard", Value::Null)),
            Action::Rpc
        );
        assert_eq!(classify_request(&req("setRoute", Value::Null)), Action::Rpc);
        assert_eq!(
            classify_request(&req("naru.hello", Value::Null)),
            Action::Hello
        );
        assert_eq!(
            classify_request(&req("naru.setRoute", json!({"route": "a/b"}))),
            Action::SetRoute("a/b".into())
        );
        assert_eq!(
            classify_request(&req("naru.setRoute", json!({"route": ""}))),
            Action::SetRoute(String::new())
        );
        for params in [
            json!({"route": 1}),
            Value::Null,
            json!({"route": "x".repeat(2000)}),
        ] {
            assert!(is_usage(classify_request(&req("naru.setRoute", params))));
        }
        assert_eq!(
            classify_request(&req("naru.navigate", json!({"hash": "#/projects/1"}))),
            Action::Navigate("#/projects/1".into())
        );
        for hash in [
            json!("https://evil.example"),
            json!("javascript:alert(1)"),
            json!("/projects"),
            json!("#"),
            json!("#x"),
            json!(3),
            Value::Null,
        ] {
            let a = classify_request(&req("naru.navigate", json!({ "hash": hash })));
            assert!(is_usage(a), "{hash}");
        }
        assert!(is_usage(classify_request(&req("naru.exec", Value::Null))));
    }

    #[test]
    fn set_context_takes_optional_strings_clamped() {
        assert_eq!(
            classify_request(&req("naru.setContext", json!({"label": "L"}))),
            Action::SetContext {
                label: Some("L".into()),
                detail: None
            }
        );
        assert_eq!(
            classify_request(&req("naru.setContext", json!({}))),
            Action::SetContext {
                label: None,
                detail: None
            }
        );
        assert!(is_usage(classify_request(&req(
            "naru.setContext",
            json!({"label": 4})
        ))));
        match classify_request(&req("naru.setContext", json!({"detail": "d".repeat(500)}))) {
            Action::SetContext {
                detail: Some(d), ..
            } => assert_eq!(d.len(), 200),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn the_message_builders_match_the_protocol() {
        assert_eq!(
            ok_reply(&json!(3), json!({"a": 1})),
            json!({"naru": 2, "id": 3, "result": {"a": 1}})
        );
        assert_eq!(
            error_reply(&json!("x"), "unavailable", "down"),
            json!({"naru": 2, "id": "x", "error": {"code": "unavailable", "message": "down"}})
        );
        assert_eq!(
            event_message("route", json!({"route": "a"})),
            json!({"naru": 2, "event": "route", "data": {"route": "a"}})
        );
    }

    #[test]
    fn navigate_maps_the_plugins_own_route_and_the_apps() {
        let go = |hash: &str| navigate_target("cc-dashboard", hash);
        assert_eq!(go("#/p/cc-dashboard"), Target::Own(String::new()));
        assert_eq!(
            go("#/p/cc-dashboard/sessions/a%20b"),
            Target::Own("sessions/a b".into())
        );
        // A bad escape is kept as written.
        assert_eq!(go("#/p/cc-dashboard/x%zz"), Target::Own("x%zz".into()));
        assert_eq!(go("#/projects/3"), Target::App("projects/3".into()));
        assert_eq!(
            go("#/projects/3/dashboard"),
            Target::App("projects/3/dashboard".into())
        );
        assert_eq!(go("#/inbox"), Target::App("inbox".into()));
        // Another plugin's page, an unknown route, a prefix lookalike.
        for hash in [
            "#/p/other",
            "#/p/cc-dashboard-two",
            "#/nowhere",
            "#/projects/x",
            "#/projects/3/nope",
            "#/",
            "#",
        ] {
            assert_eq!(go(hash), Target::Ignore, "{hash}");
        }
    }

    #[test]
    fn the_web_view_is_confined_to_blank_pages_and_plugin_ui_files() {
        let base = "http://127.0.0.1:7771";
        let ok = |u: &str| navigation_allowed(base, u);
        assert!(ok("about:blank"));
        assert!(ok("about:srcdoc"));
        assert!(ok(
            "http://127.0.0.1:7771/plugins/cc-dashboard/ui/index.html"
        ));
        assert!(ok(
            "http://127.0.0.1:7771/plugins/cc-dashboard/ui/a/b.html?x=1#k=abc"
        ));
        assert!(navigation_allowed(
            "http://127.0.0.1:7771/",
            "http://127.0.0.1:7771/plugins/echo/ui/p.html#k=1"
        ));
        for bad in [
            "https://example.com/",
            "http://127.0.0.1:77711/plugins/echo/ui/p.html",
            "http://127.0.0.1:7771.evil.com/plugins/echo/ui/p.html",
            "http://127.0.0.1:7771@evil.com/plugins/echo/ui/p.html",
            "http://127.0.0.1:7771/plugins/echo/ui/../x",
            "http://127.0.0.1:7771/plugins/echo/ui/a/../../../config",
            "http://127.0.0.1:7771/plugins/echo/ui/%2e%2e/x",
            "http://127.0.0.1:7771/plugins/echo/ui/a\\x",
            "http://127.0.0.1:7771/plugins/Echo/ui/p.html",
            "http://127.0.0.1:7771/plugins/e/ui/p.html",
            "http://127.0.0.1:7771/plugins/../ui/p.html",
            "http://127.0.0.1:7771/plugins/echo/p.html",
            "http://127.0.0.1:7771/plugins/echo",
            "http://127.0.0.1:7771/plugins/sdk.js",
            "http://127.0.0.1:7771/api/plugins",
            "http://127.0.0.1:7771/api/live/boards/5/render",
            "javascript:alert(1)",
            "data:text/html,hi",
            "file:///etc/passwd",
            "about:config",
            "",
        ] {
            assert!(!ok(bad), "{bad}");
        }
    }

    #[test]
    fn the_frame_src_encodes_each_segment_and_carries_the_key_in_the_fragment() {
        assert_eq!(
            frame_src("http://h:1/", "echo", "a b/ü.html", "K"),
            "http://h:1/plugins/echo/ui/a%20b/%C3%BC.html#k=K"
        );
        assert_eq!(
            frame_src("http://h:1", "echo", "/index.html", "K"),
            "http://h:1/plugins/echo/ui/index.html#k=K"
        );
        assert_ne!(new_key(), new_key());
        assert_eq!(new_key().len(), 32);
    }

    #[test]
    fn the_host_document_holds_one_sandboxed_frame_and_the_relay() {
        let doc = host_document(
            "http://h/plugins/echo/ui/i.html#k=1\"><b>",
            "rgb(6, 10, 16)",
        );
        assert!(doc.contains(
            "<iframe id=\"f\" sandbox=\"allow-scripts\" src=\"http://h/plugins/echo/ui/i.html#k=1&quot;&gt;&lt;b&gt;\">"
        ));
        assert_eq!(doc.matches("<iframe").count(), 1);
        assert!(!doc.contains("<b>"));
        assert!(doc.contains("background:rgb(6, 10, 16)"));
        assert!(doc.contains("e.source!==f.contentWindow"));
        assert!(doc.contains("window.ipc.postMessage(JSON.stringify(e.data))"));
        assert!(doc.contains("window.__naruPost=function(m)"));
        // A background that is not a colour is not written into the style.
        let doc = host_document("x", "red;}</style><script>1</script>");
        assert!(doc.contains("background:#060a10"));
        assert!(!doc.contains("red;"));
    }

    #[test]
    fn the_theme_is_the_boards_naru_vocabulary() {
        let vars: BTreeMap<String, String> = [
            ("--bg-rgb", "6, 10, 16"),
            ("--text-rgb", "184, 221, 232"),
            ("--muted-rgb", "1, 2, 3"),
            ("--panel", "#0b1119"),
            ("--panel-raised", "#101822"),
            ("--edge-rgb", "10, 20, 30"),
            ("--cyan-rgb", "0, 229, 255"),
            ("--green-rgb", "0, 255, 100"),
            ("color-scheme", "dark"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
        let t = theme_vars(&vars);
        assert_eq!(t["--naru-bg"], "rgb(6, 10, 16)");
        assert_eq!(t["--naru-fg"], "rgb(184, 221, 232)");
        assert_eq!(t["--naru-surface"], "#0b1119");
        assert_eq!(t["--naru-ring"], "rgba(10, 20, 30, 0.35)");
        assert_eq!(t["--naru-accent"], "rgb(0, 229, 255)");
        assert_eq!(t["--naru-color-scheme"], "dark");
        // Unset variables are omitted, so the frame's fallback applies.
        assert!(!t.contains_key("--naru-accent-2"));
        assert!(!t.contains_key("--naru-bad"));
        let mut light = vars;
        light.insert("color-scheme".into(), "light".into());
        assert_eq!(theme_vars(&light)["--naru-color-scheme"], "light");
        light.insert("color-scheme".into(), "light dark".into());
        assert_eq!(theme_vars(&light)["--naru-color-scheme"], "dark");
    }
}
