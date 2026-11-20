//! The Settings screen's System tab: the Server section (what `naru serve`
//! starts with), the host this runs on, and Restart server
//! (`ServeSection`, `SystemSection`, `systemMeter.ts`, `serveDraft.ts`).
//!
//! **Server.** The stored values are the config file's (`config::serve_settings`,
//! read off the main thread) and are saved with `config::save_serve`, under the
//! keys `update_config_serve` builds (`config::SERVE_*`), the changed ones only
//! (a blank port or an empty host list is `None`, the removed key; a switch is
//! an explicit boolean). What the running serve is *using* (effective values,
//! the command-line flags pinning a key, and whether a restart is needed) is
//! serve-process state: it comes over HTTP from `Serve::get("/api/config/serve")`,
//! and when serve is down the section says so and shows the stored values alone.
//! The pure parts are `serveDraft.ts`'s (port range, host list, what changed).
//!
//! **System.** `core::system::snapshot` and the naru-audio daemon's loaded models
//! (`audio::loaded_models` at `audio::daemon_url`), the calls `/api/system` and
//! `/api/system/audio-models` make, polled every 3 s while the tab is open
//! (one poller per visit) and read off the main thread. `null` is not zero: a
//! figure the host did not report is `not reported`, never a bar (the rules of
//! `systemMeter.ts`, ported).
//!
//! **Restart server** is `POST /api/restart` on serve (serve state), armed by a
//! first press and run by the second, as the web's confirm.

use super::{
    Save, button, error_label, heading_h, label, line_input, locked, muted, save_error, save_row,
    switch, textarea, unloaded,
};
use crate::Main;
use crate::serve::Serve;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, Subscription, WeakEntity, Window, div, px,
};
use gpui_component::ActiveTheme;
use gpui_component::input::{InputEvent, InputState, TextareaState};
use naru::core::SystemInfo;
use naru::core::audio::{self, LoadedModel};
use naru::core::config::{self, ServeSettings};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::time::Duration;

/// How often the host is read while the tab is open (the web's `pollMs`).
pub const TICK: Duration = Duration::from_secs(3);

// --- the host's figures (`systemMeter.ts`) -------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
    Ok,
    Warn,
    Crit,
}

/// A percentage the host reported, clamped to 0..=100; `None` for an unknown or
/// non-finite one.
pub fn clamp_pct(pct: Option<f64>) -> Option<f64> {
    pct.filter(|p| p.is_finite()).map(|p| p.clamp(0.0, 100.0))
}

/// `used` as a percentage of `total`, clamped; `None` when either is missing or
/// the total is zero (a host with no swap is not a host whose swap is 0% full).
pub fn used_pct(used: Option<u64>, total: Option<u64>) -> Option<f64> {
    let (used, total) = (used?, total?);
    (total > 0)
        .then(|| clamp_pct(Some(used as f64 / total as f64 * 100.0)))
        .flatten()
}

/// Meter colour band: warn from 70, crit from 90.
pub fn severity(pct: f64) -> Severity {
    if pct >= 90.0 {
        Severity::Crit
    } else if pct >= 70.0 {
        Severity::Warn
    } else {
        Severity::Ok
    }
}

/// A byte count in binary units (`15.6 GiB`); `None` is the em dash.
pub fn format_bytes(bytes: Option<u64>) -> String {
    let Some(bytes) = bytes else {
        return "—".to_string();
    };
    const UNITS: [&str; 6] = ["B", "KiB", "MiB", "GiB", "TiB", "PiB"];
    let mut n = bytes as f64;
    let mut unit = 0;
    while n >= 1024.0 && unit < UNITS.len() - 1 {
        n /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{} {}", n.round() as u64, UNITS[0])
    } else {
        format!("{n:.1} {}", UNITS[unit])
    }
}

/// An uptime in seconds as `3d 4h`, `4h 12m`, `12m` or `45s`.
pub fn format_uptime(secs: Option<u64>) -> String {
    let Some(s) = secs else {
        return "—".to_string();
    };
    let (d, h, m) = (s / 86_400, s % 86_400 / 3600, s % 3600 / 60);
    if d > 0 {
        format!("{d}d {h}h")
    } else if h > 0 {
        format!("{h}h {m}m")
    } else if m > 0 {
        format!("{m}m")
    } else {
        format!("{s}s")
    }
}

/// Total resident bytes across the daemon's loaded models.
pub fn total_resident_bytes(models: &[LoadedModel]) -> u64 {
    models.iter().map(|m| m.resident_bytes).sum()
}

/// A meter row as text: `45% — detail`, or `not reported — detail`.
pub fn meter_text(pct: Option<f64>, detail: &str) -> String {
    match pct {
        Some(p) => format!("{p:.0}% — {detail}"),
        None => format!("not reported — {detail}"),
    }
}

// --- the Server section (`serveDraft.ts`) -----------------------------------------

pub const MIN_PORT: u32 = 1;
pub const MAX_PORT: u32 = 65_535;

/// The switches: JSON key (and id slug), config key, title, blurb.
pub const BOOLS: [(&str, &str, &str, &str); 6] = [
    (
        "lan",
        config::SERVE_LAN,
        "LAN access",
        "binds 0.0.0.0 and skips the Host check; no authentication, so every device on the \
         network gets full access. Needs a restart.",
    ),
    (
        "watch_queue",
        config::SERVE_WATCH_TODO,
        "Queue watcher",
        "auto-starts an agent on actionable todo tasks. Takes effect live, within a minute.",
    ),
    (
        "watch_inbox",
        config::SERVE_WATCH_INBOX,
        "Inbox watcher",
        "auto-triages pending change requests. Takes effect live, within a minute.",
    ),
    (
        "watch_cost",
        config::SERVE_WATCH_COST,
        "Cost guard",
        "stops and reports runaway sessions. Takes effect live, within a minute.",
    ),
    (
        "watch_retro",
        config::SERVE_WATCH_RETRO,
        "Retrospective",
        "periodically reviews finished task sessions. Takes effect live, within an hour (its tick).",
    ),
    (
        "watch_workflows",
        config::SERVE_WATCH_WORKFLOWS,
        "Time workflows",
        "runs due time-triggered workflows. Takes effect live, within a minute.",
    ),
];

/// What a switch is when the config says nothing (`api.rs`'s
/// `WATCH_WORKFLOWS_DEFAULT` is true; every other is off).
pub fn bool_default(slug: &str) -> bool {
    slug == "watch_workflows"
}

/// The key's flag name, for "set by --lan on the command line".
pub fn flag_name(key: &str) -> String {
    format!("--{}", key.replace('_', "-"))
}

/// The complaint about the port box, or `None`; blank is the default.
pub fn port_error(text: &str) -> Option<String> {
    let t = text.trim();
    if t.is_empty() {
        return None;
    }
    if !t.bytes().all(|c| c.is_ascii_digit()) {
        return Some("not a whole number".to_string());
    }
    match t.parse::<u32>() {
        Ok(n) if (MIN_PORT..=MAX_PORT).contains(&n) => None,
        _ => Some(format!("must be between {MIN_PORT} and {MAX_PORT}")),
    }
}

/// The names in the hosts box: one per line or comma separated, lowercased.
pub fn parse_hosts(text: &str) -> Vec<String> {
    text.split(|c: char| c.is_whitespace() || c == ',')
        .map(|h| h.trim().to_lowercase())
        .filter(|h| !h.is_empty())
        .collect()
}

/// The complaint about the hosts box, or `None`.
pub fn hosts_error(text: &str) -> Option<String> {
    parse_hosts(text)
        .into_iter()
        .find(|h| h.contains(['/', ':']))
        .map(|bad| format!("{bad}: give a bare hostname, no scheme, path or port"))
}

/// The config file's `serve` section as read, and the defaults behind it.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Stored {
    pub port: Option<u16>,
    pub allow_host: Option<Vec<String>>,
    /// In [`BOOLS`] order.
    pub bools: [Option<bool>; 6],
    pub defaults: [bool; 6],
}

impl Stored {
    fn from_settings(s: &ServeSettings) -> Stored {
        Stored {
            port: s.port,
            allow_host: s.allow_host.clone(),
            bools: [
                s.lan,
                s.watch_queue,
                s.watch_inbox,
                s.watch_cost,
                s.watch_retro,
                s.watch_workflows,
            ],
            defaults: BOOLS.map(|(slug, ..)| bool_default(slug)),
        }
    }

    /// What a switch shows when loaded: the value, else its default.
    pub fn shown(&self, i: usize) -> bool {
        self.bools[i].unwrap_or(self.defaults[i])
    }
}

/// The boxes as typed.
#[derive(Clone, Debug, PartialEq)]
pub struct Draft {
    pub port: String,
    pub hosts: String,
    pub bools: [bool; 6],
}

/// The draft a freshly read section starts as.
pub fn draft_from(stored: &Stored) -> Draft {
    Draft {
        port: stored.port.map(|p| p.to_string()).unwrap_or_default(),
        hosts: stored.allow_host.clone().unwrap_or_default().join("\n"),
        bools: std::array::from_fn(|i| stored.shown(i)),
    }
}

/// True when nothing drafted would be refused.
pub fn is_savable(d: &Draft) -> bool {
    port_error(&d.port).is_none() && hosts_error(&d.hosts).is_none()
}

fn port_of(d: &Draft) -> Option<u32> {
    d.port.trim().parse().ok()
}

/// True when the draft differs from what was read, or holds a refused value.
pub fn is_dirty(stored: &Stored, d: &Draft) -> bool {
    !is_savable(d)
        || port_of(d) != stored.port.map(u32::from)
        || parse_hosts(&d.hosts) != stored.allow_host.clone().unwrap_or_default()
        || (0..6).any(|i| d.bools[i] != stored.shown(i))
}

/// The keys to save (`update_config_serve`'s): only those that changed. A blank
/// port or an empty host list is `None`.
pub fn changed_serve(stored: &Stored, d: &Draft) -> HashMap<String, Option<Value>> {
    if !is_savable(d) {
        return HashMap::new();
    }
    let mut out = HashMap::new();
    if port_of(d) != stored.port.map(u32::from) {
        out.insert(config::SERVE_PORT.to_string(), port_of(d).map(|p| json!(p)));
    }
    let hosts = parse_hosts(&d.hosts);
    if hosts != stored.allow_host.clone().unwrap_or_default() {
        out.insert(
            config::SERVE_ALLOW_HOST.to_string(),
            (!hosts.is_empty()).then(|| json!(hosts)),
        );
    }
    for (i, (_, key, ..)) in BOOLS.iter().enumerate() {
        if d.bools[i] != stored.shown(i) {
            out.insert(key.to_string(), Some(json!(d.bools[i])));
        }
    }
    out
}

/// What the running serve says about itself (`GET /api/config/serve`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Info {
    pub port_effective: Option<u64>,
    pub port_default: Option<u64>,
    pub port_flag: Option<u64>,
    /// The `--allow-host` flags, when any.
    pub hosts_flag: Option<Vec<String>>,
    pub hosts_effective: Vec<String>,
    /// In [`BOOLS`] order: the flag pinning each switch, if any.
    pub flags: [Option<bool>; 6],
    pub defaults: [Option<bool>; 6],
    pub restart_required: bool,
}

pub fn parse_info(v: &Value) -> Info {
    let strings = |x: &Value| -> Vec<String> {
        x.as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|s| s.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default()
    };
    Info {
        port_effective: v["port"]["effective"].as_u64(),
        port_default: v["port"]["default"].as_u64(),
        port_flag: v["port"]["flag"].as_u64(),
        hosts_flag: v["allow_host"]["flag"]
            .is_array()
            .then(|| strings(&v["allow_host"]["flag"])),
        hosts_effective: strings(&v["allow_host"]["effective"]),
        flags: BOOLS.map(|(slug, ..)| v[slug]["flag"].as_bool()),
        defaults: BOOLS.map(|(slug, ..)| v[slug]["default"].as_bool()),
        restart_required: v["restart_required"].as_bool().unwrap_or(false),
    }
}

/// What a read of the section answers.
#[derive(Clone)]
pub struct ServeView {
    stored: Stored,
    /// The running serve's answer, or why there is none.
    info: Result<Info, String>,
}

fn read_serve() -> Result<ServeView, String> {
    let settings = config::serve_settings()?;
    let mut stored = Stored::from_settings(&settings);
    let base = crate::serve::base_url();
    let info = crate::guard::check_serve(&base)
        .and_then(|()| Serve::new(&base).get("/api/config/serve"))
        .map(|v| parse_info(&v));
    if let Ok(i) = &info {
        for (k, d) in i.defaults.iter().enumerate() {
            if let Some(d) = d {
                stored.defaults[k] = *d;
            }
        }
    }
    Ok(ServeView { stored, info })
}

/// The Server section's state.
#[derive(Default)]
pub struct ServeForm {
    seq: u64,
    loaded: Option<Result<ServeView, String>>,
    port: Option<Entity<InputState>>,
    hosts: Option<Entity<TextareaState>>,
    bools: [bool; 6],
    status: Save,
    _subs: Vec<Subscription>,
}

impl ServeForm {
    pub fn loaded(&self) -> bool {
        matches!(self.loaded, Some(Ok(_)))
    }
    pub fn status(&self) -> &Save {
        &self.status
    }
    /// Whether the running serve answered the last read.
    pub fn serve_reachable(&self) -> Option<bool> {
        match &self.loaded {
            Some(Ok(v)) => Some(v.info.is_ok()),
            _ => None,
        }
    }
    pub fn restart_required(&self) -> bool {
        matches!(&self.loaded, Some(Ok(ServeView { info: Ok(i), .. })) if i.restart_required)
    }

    fn draft(&self, cx: &App) -> Option<Draft> {
        Some(Draft {
            port: self.port.as_ref()?.read(cx).value().to_string(),
            hosts: self.hosts.as_ref()?.read(cx).value().to_string(),
            bools: self.bools,
        })
    }

    fn dirty(&self, cx: &App) -> bool {
        match (&self.loaded, self.draft(cx)) {
            (Some(Ok(v)), Some(d)) => is_dirty(&v.stored, &d),
            _ => false,
        }
    }
}

/// The host section's state: the figures, the poller and the restart.
#[derive(Default)]
pub struct Host {
    polling: bool,
    seq: u64,
    applied: u64,
    info: Option<SystemInfo>,
    /// `None` while unread; `Some(None)` when the daemon could not be asked.
    models: Option<Option<Vec<LoadedModel>>>,
    restart_armed: bool,
    restart: Option<Result<(), String>>,
}

impl Host {
    pub fn has_info(&self) -> bool {
        self.info.is_some()
    }
    pub fn polling(&self) -> bool {
        self.polling
    }
    pub fn restart_result(&self) -> Option<&Result<(), String>> {
        self.restart.as_ref()
    }
}

/// The System tab's state.
#[derive(Default)]
pub struct System {
    pub(crate) serve: ServeForm,
    pub(crate) host: Host,
}

impl System {
    pub fn serve(&self) -> &ServeForm {
        &self.serve
    }
    pub fn host(&self) -> &Host {
        &self.host
    }
}

impl Main {
    pub(crate) fn load_system(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.load_serve(window, cx);
        self.start_system_poll(window, cx);
        self.refresh_system(window, cx);
    }

    fn load_serve(&mut self, window: &Window, cx: &mut Context<Self>) {
        // A save in flight re-reads when it lands; a read issued meanwhile could
        // see the file before the write and then win on its newer sequence.
        if self.prefs.system.serve.status == Save::Saving {
            return;
        }
        self.prefs.system.serve.seq += 1;
        let seq = self.prefs.system.serve.seq;
        let task = cx.background_spawn(async move {
            crate::guard::check_config()?;
            read_serve()
        });
        cx.spawn_in(window, async move |this, cx| {
            let read = task.await;
            this.update_in(cx, |this, window, cx| {
                this.serve_read(seq, read, None, window, cx)
            })
            .ok();
        })
        .detach();
    }

    fn serve_read(
        &mut self,
        seq: u64,
        read: Result<ServeView, String>,
        // The boxes as they were when a save started: each is re-seeded from
        // what landed only if it still holds that.
        snapshot: Option<Draft>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.prefs.system.serve.seq != seq {
            return;
        }
        match read {
            Err(e) => match self.prefs.system.serve.loaded {
                Some(Ok(_)) => eprintln!("naru-desktop: serve settings reload failed: {e}"),
                _ => self.prefs.system.serve.loaded = Some(Err(e)),
            },
            Ok(view) => {
                let s = &mut self.prefs.system.serve;
                let clean = !s.dirty(cx);
                let current = s.draft(cx);
                let draft = draft_from(&view.stored);
                if s.port.is_none() {
                    let port = cx.new(|cx| {
                        InputState::new(window, cx)
                            .placeholder(
                                view.info
                                    .as_ref()
                                    .ok()
                                    .and_then(|i| i.port_default)
                                    .unwrap_or(u64::from(config::DEFAULT_SERVE_PORT))
                                    .to_string(),
                            )
                            .default_value(draft.port.clone())
                    });
                    let hosts = cx.new(|cx| {
                        TextareaState::new(window, cx)
                            .auto_grow(2, 6)
                            .default_value(draft.hosts.clone())
                    });
                    let s = &mut self.prefs.system.serve;
                    s._subs = vec![
                        cx.subscribe(&port, |this, _, e: &InputEvent, cx| {
                            this.serve_edited(e, cx)
                        }),
                        cx.subscribe(&hosts, |this, _, e: &InputEvent, cx| {
                            this.serve_edited(e, cx)
                        }),
                    ];
                    s.port = Some(port);
                    s.hosts = Some(hosts);
                    s.bools = draft.bools;
                } else {
                    let same = |pick: fn(&Draft) -> String| match (&snapshot, &current) {
                        (Some(a), Some(b)) => pick(a) == pick(b),
                        _ => clean,
                    };
                    if same(|d| d.port.clone())
                        && let Some(p) = &s.port
                    {
                        p.update(cx, |i, cx| i.set_value(draft.port.clone(), window, cx));
                    }
                    if same(|d| d.hosts.clone())
                        && let Some(h) = &s.hosts
                    {
                        h.update(cx, |i, cx| i.set_value(draft.hosts.clone(), window, cx));
                    }
                    for i in 0..6 {
                        let keep = match (&snapshot, &current) {
                            (Some(a), Some(b)) => a.bools[i] == b.bools[i],
                            _ => clean,
                        };
                        if keep {
                            s.bools[i] = draft.bools[i];
                        }
                    }
                }
                self.prefs.system.serve.loaded = Some(Ok(view));
            }
        }
        cx.notify();
    }

    fn serve_edited(&mut self, event: &InputEvent, cx: &mut Context<Self>) {
        if matches!(event, InputEvent::Change) && self.prefs.system.serve.status == Save::Saved {
            self.prefs.system.serve.status = Save::Idle;
        }
        cx.notify();
    }

    fn toggle_serve_bool(&mut self, i: usize, cx: &mut Context<Self>) {
        let s = &mut self.prefs.system.serve;
        s.bools[i] = !s.bools[i];
        if s.status == Save::Saved {
            s.status = Save::Idle;
        }
        cx.notify();
    }

    /// Saves what changed with `config::save_serve`, then re-reads (the config
    /// and the running serve) and re-seeds from what landed.
    fn save_serve(&mut self, window: &Window, cx: &mut Context<Self>) {
        let s = &self.prefs.system.serve;
        let (Some(Ok(view)), Some(draft)) = (&s.loaded, s.draft(cx)) else {
            return;
        };
        let snapshot = draft.clone();
        let changed = changed_serve(&view.stored, &draft);
        if changed.is_empty() || s.status == Save::Saving {
            return;
        }
        let s = &mut self.prefs.system.serve;
        s.status = Save::Saving;
        s.seq += 1;
        let seq = s.seq;
        let task = cx.background_spawn(async move {
            crate::guard::check_config()?;
            locked(|| config::save_serve(&changed)).map_err(save_error)?;
            read_serve()
        });
        cx.spawn_in(window, async move |this, cx| {
            let written = task.await;
            this.update_in(cx, |this, window, cx| match written {
                Ok(fresh) => {
                    this.prefs.system.serve.status = Save::Saved;
                    this.serve_read(seq, Ok(fresh), Some(snapshot), window, cx);
                }
                Err(e) => {
                    this.prefs.system.serve.status = Save::Failed(e);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// One poller per visit: reads the host every [`TICK`] until the tab is left.
    fn start_system_poll(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.prefs.system.host.polling {
            return;
        }
        self.prefs.system.host.polling = true;
        let executor = cx.background_executor().clone();
        cx.spawn_in(window, async move |this, cx| {
            loop {
                executor.timer(TICK).await;
                let keep = this.update_in(cx, |this, window, cx| {
                    if this.prefs_tab() != Some("system") {
                        this.prefs.system.host.polling = false;
                        return false;
                    }
                    this.refresh_system(window, cx);
                    true
                });
                if !matches!(keep, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    fn refresh_system(&mut self, window: &Window, cx: &mut Context<Self>) {
        let h = &mut self.prefs.system.host;
        h.seq += 1;
        let seq = h.seq;
        let task = cx.background_spawn(async move {
            let info = naru::core::system::snapshot();
            // Behind the same guards as every other call: a debug build never asks
            // the real daemon, or one named by a config it must not read.
            let models = crate::guard::check_config()
                .ok()
                .and_then(|()| audio::daemon_url())
                .filter(|url| crate::guard::check_audio(url).is_ok())
                .and_then(|url| audio::loaded_models(&url));
            (info, models)
        });
        cx.spawn_in(window, async move |this, cx| {
            let (info, models) = task.await;
            this.update(cx, |this, cx| {
                let h = &mut this.prefs.system.host;
                // An older read never replaces a newer one.
                if seq > h.applied {
                    h.applied = seq;
                    h.info = Some(info);
                    h.models = Some(models);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn arm_restart(&mut self, armed: bool, cx: &mut Context<Self>) {
        self.prefs.system.host.restart_armed = armed;
        cx.notify();
    }

    /// `POST /api/restart` on serve, off the main thread.
    fn restart_server(&mut self, window: &Window, cx: &mut Context<Self>) {
        let h = &mut self.prefs.system.host;
        if !h.restart_armed {
            return;
        }
        h.restart_armed = false;
        h.restart = None;
        let task = cx.background_spawn(async move {
            let base = crate::serve::base_url();
            crate::guard::check_serve(&base)?;
            Serve::new(&base).post("/api/restart", &json!({})).map(drop)
        });
        cx.spawn_in(window, async move |this, cx| {
            let done = task.await;
            this.update(cx, |this, cx| {
                this.prefs.system.host.restart = Some(done);
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }
}

fn meter(id: &str, name: &str, pct: Option<f64>, detail: String, cx: &App) -> AnyElement {
    let theme = cx.theme();
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(label(
            &format!("prefs-sys-{id}"),
            format!("{name}: {}", meter_text(pct, &detail)),
        ))
        .children(pct.map(|p| {
            let fill = match severity(p) {
                Severity::Ok => theme.success,
                Severity::Warn => theme.warning,
                Severity::Crit => theme.danger,
            };
            div()
                .w(px(320.))
                .h(px(6.))
                .rounded(theme.radius)
                .bg(theme.muted)
                .child(
                    div()
                        .h_full()
                        .w(gpui::relative((p / 100.0) as f32))
                        .rounded(theme.radius)
                        .bg(fill),
                )
        }))
        .into_any_element()
}

fn render_host(main: &WeakEntity<Main>, h: &Host, cx: &App) -> AnyElement {
    let title = heading_h("System", cx);
    let Some(info) = &h.info else {
        return div()
            .flex()
            .flex_col()
            .gap_2()
            .child(title)
            .child(muted("Loading…", cx))
            .into_any_element();
    };
    let models = match &h.models {
        Some(Some(m)) if !m.is_empty() => format!(
            "{} — {}",
            format_bytes(Some(total_resident_bytes(m))),
            m.iter()
                .map(|m| format!(
                    "{} · {} · {} · {}",
                    m.name,
                    m.kind,
                    format_bytes(Some(m.resident_bytes)),
                    m.state
                ))
                .collect::<Vec<_>>()
                .join("; ")
        ),
        Some(Some(_)) => "no models loaded".to_string(),
        _ => "naru-audio not running".to_string(),
    };
    let disk = match (info.disk_total_bytes, info.disk_free_bytes) {
        (Some(t), Some(f)) => (
            used_pct(Some(t.saturating_sub(f)), Some(t)),
            format!(
                "{} free of {}",
                format_bytes(Some(f)),
                format_bytes(Some(t))
            ),
        ),
        _ => (None, "not reported".to_string()),
    };
    let (arm, go, off) = (main.clone(), main.clone(), main.clone());
    let facts = [
        (
            "host",
            "Host",
            info.hostname.clone().unwrap_or_else(|| "—".to_string()),
        ),
        (
            "os",
            "OS",
            info.os.clone().unwrap_or_else(|| "—".to_string()),
        ),
        (
            "cores",
            "Cores",
            match info.cpu_cores {
                Some(c) => format!("{c} physical · {} logical", info.cpu_logical),
                None => format!("{} logical", info.cpu_logical),
            },
        ),
        (
            "load",
            "Load",
            info.load_average
                .map(|l| {
                    l.iter()
                        .map(|n| format!("{n:.2}"))
                        .collect::<Vec<_>>()
                        .join(" · ")
                })
                .unwrap_or_else(|| "not reported on this platform".to_string()),
        ),
        ("uptime", "Uptime", format_uptime(Some(info.uptime_secs))),
        (
            "process",
            "Naru process",
            format_bytes(info.process_rss_bytes),
        ),
    ];
    div()
        .flex()
        .flex_col()
        .gap_2()
        .child(title)
        .child(muted(
            "The host this server is running on, read fresh every few seconds and never stored. A \
             dash means the machine did not report that figure, which is not the same as zero.",
            cx,
        ))
        .child(meter(
            "mem",
            "Memory",
            used_pct(Some(info.ram_used_bytes), Some(info.ram_total_bytes)),
            format!(
                "{} of {}",
                format_bytes(Some(info.ram_used_bytes)),
                format_bytes(Some(info.ram_total_bytes))
            ),
            cx,
        ))
        .child(label("prefs-sys-models", format!("Voice models: {models}")))
        .child(meter(
            "swap",
            "Swap",
            used_pct(Some(info.swap_used_bytes), Some(info.swap_total_bytes)),
            if info.swap_total_bytes > 0 {
                format!(
                    "{} of {}",
                    format_bytes(Some(info.swap_used_bytes)),
                    format_bytes(Some(info.swap_total_bytes))
                )
            } else {
                "none configured".to_string()
            },
            cx,
        ))
        .child(meter(
            "cpu",
            "CPU",
            clamp_pct(Some(info.cpu_usage_pct)),
            info.cpu_model
                .clone()
                .unwrap_or_else(|| "model not reported".to_string()),
            cx,
        ))
        .child(meter(
            "disk",
            "Disk (Naru database volume)",
            disk.0,
            disk.1,
            cx,
        ))
        .children(info.gpu.as_ref().map(|g| {
            meter(
                "gpu",
                "GPU",
                clamp_pct(g.usage_pct),
                match g.vram_bytes {
                    Some(v) => format!("{} · {} VRAM", g.name, format_bytes(Some(v))),
                    None => format!("{} · shared memory", g.name),
                },
                cx,
            )
        }))
        .children(facts.into_iter().map(|(id, name, value)| {
            label(&format!("prefs-sys-{id}"), format!("{name}: {value}")).into_any_element()
        }))
        .child(heading_h("Restart server", cx))
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .children(if h.restart_armed {
                    vec![
                        muted("Relaunches Naru (picks up a rebuilt binary).", cx)
                            .into_any_element(),
                        button(
                            "prefs-restart-confirm".to_string(),
                            "Confirm restart",
                            false,
                            true,
                            cx,
                        )
                        .on_click(move |_, window, cx| {
                            go.update(cx, |m, cx| m.restart_server(window, cx)).ok();
                        })
                        .into_any_element(),
                        button(
                            "prefs-restart-cancel".to_string(),
                            "Cancel",
                            false,
                            true,
                            cx,
                        )
                        .on_click(move |_, _, cx| {
                            off.update(cx, |m, cx| m.arm_restart(false, cx)).ok();
                        })
                        .into_any_element(),
                    ]
                } else {
                    vec![
                        button(
                            "prefs-restart".to_string(),
                            "Restart server",
                            false,
                            true,
                            cx,
                        )
                        .on_click(move |_, _, cx| {
                            arm.update(cx, |m, cx| m.arm_restart(true, cx)).ok();
                        })
                        .into_any_element(),
                    ]
                }),
        )
        .children(match &h.restart {
            Some(Ok(())) => {
                Some(label("prefs-restart-result", "restarting…".to_string()).into_any_element())
            }
            Some(Err(e)) => {
                Some(error_label("prefs-restart-error", e.clone(), cx).into_any_element())
            }
            None => None,
        })
        .into_any_element()
}

fn render_serve(main: &WeakEntity<Main>, s: &ServeForm, cx: &App) -> AnyElement {
    let title = heading_h("Server", cx);
    let (Some(Ok(view)), Some(port), Some(hosts)) = (&s.loaded, &s.port, &s.hosts) else {
        let error = match &s.loaded {
            Some(Err(e)) => Some(e.as_str()),
            _ => None,
        };
        return div()
            .flex()
            .flex_col()
            .gap_2()
            .child(title)
            .child(unloaded("prefs-serve", error, cx))
            .into_any_element();
    };
    let draft = s.draft(cx).unwrap_or_else(|| draft_from(&view.stored));
    let dirty = is_dirty(&view.stored, &draft);
    let savable = is_savable(&draft);
    let info = view.info.as_ref().ok();
    let pin = |id: &str, flag: Option<String>| {
        flag.map(|f| {
            label(
                &format!("prefs-serve-{id}-pin"),
                format!("set by {f} on the command line (this run ignores the config value)"),
            )
            .text_color(cx.theme().muted_foreground)
        })
    };
    let port_pin = info.and_then(|i| i.port_flag).map(|_| flag_name("port"));
    let hosts_pin = info
        .and_then(|i| i.hosts_flag.as_ref())
        .map(|_| flag_name("allow_host"));
    let switches = BOOLS.iter().enumerate().map(|(i, (slug, _, name, blurb))| {
        let flag = info.and_then(|inf| inf.flags[i]);
        let on = flag.unwrap_or(s.bools[i]);
        let main = main.clone();
        let id = slug.replace('_', "-");
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .flex()
                    .gap_2()
                    .items_baseline()
                    .child(*name)
                    .child(muted(*slug, cx)),
            )
            .child(muted(*blurb, cx))
            .child(
                switch(&format!("prefs-serve-{id}"), name, on, cx)
                    .when(flag.is_some(), |d| d.opacity(0.5))
                    .on_click(move |_, _, cx| {
                        if flag.is_none() {
                            main.update(cx, |m, cx| m.toggle_serve_bool(i, cx)).ok();
                        }
                    }),
            )
            .children(pin(&id, flag.map(|_| flag_name(slug))))
    });
    let save = main.clone();
    div()
        .flex()
        .flex_col()
        .gap_2()
        .child(title)
        .child(muted(
            "What naru serve starts with, so a bare naru serve can run as a service. A \
             command-line flag beats these settings.",
            cx,
        ))
        .children(match &view.info {
            Err(e) => Some(
                error_label(
                    "prefs-serve-unavailable",
                    format!(
                        "The running serve is not reachable ({e}): what it is using, its flags and \
                         whether a restart is needed are unknown. The saved values below are the \
                         config file's."
                    ),
                    cx,
                )
                .into_any_element(),
            ),
            Ok(i) if i.restart_required => Some(
                error_label(
                    "prefs-serve-restart-required",
                    "Restart required: the port, LAN access or allowed hosts saved here differ from \
                     what this server is running with."
                        .to_string(),
                    cx,
                )
                .into_any_element(),
            ),
            Ok(_) => None,
        })
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(div().flex().gap_2().items_baseline().child("Port").child(muted("port", cx)))
                .child(muted(
                    format!(
                        "blank = {}; running on {}. Needs a restart.",
                        info.and_then(|i| i.port_default).unwrap_or(u64::from(config::DEFAULT_SERVE_PORT)),
                        info.and_then(|i| i.port_effective).map_or("unknown".to_string(), |p| p.to_string())
                    ),
                    cx,
                ))
                .child(div().w(px(120.)).child(line_input("prefs-serve-port", "Port", port)))
                .when_some(port_error(&draft.port), |d, e| d.child(error_label("prefs-serve-port-error", e, cx)))
                .children(pin("port", port_pin)),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(div().flex().gap_2().items_baseline().child("Allowed hosts").child(muted("allow_host", cx)))
                .child(muted(
                    "Under LAN access, also trust these exact hostnames (one per line or comma \
                     separated). Needs a restart.",
                    cx,
                ))
                .child(div().w(px(360.)).child(textarea("prefs-serve-hosts", "Allowed hosts", hosts)))
                .when_some(hosts_error(&draft.hosts), |d, e| d.child(error_label("prefs-serve-hosts-error", e, cx)))
                .children(pin("hosts", hosts_pin)),
        )
        .children(switches)
        .child(save_row(
            "prefs-serve",
            "save server",
            dirty && savable,
            dirty && savable,
            &s.status,
            cx,
            move |window, cx| {
                save.update(cx, |m, cx| m.save_serve(window, cx)).ok();
            },
        ))
        .into_any_element()
}

pub fn render(main: &WeakEntity<Main>, prefs: &super::Prefs, cx: &App) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap_4()
        .child(render_serve(main, &prefs.system.serve, cx))
        .child(render_host(main, &prefs.system.host, cx))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stored(port: Option<u16>, hosts: Option<&[&str]>, lan: Option<bool>) -> Stored {
        let mut s = Stored::from_settings(&ServeSettings::default());
        s.port = port;
        s.allow_host = hosts.map(|h| h.iter().map(|x| x.to_string()).collect());
        s.bools[0] = lan;
        s
    }

    #[test]
    fn a_missing_figure_is_not_zero() {
        assert_eq!(used_pct(Some(1), Some(4)), Some(25.0));
        assert_eq!(used_pct(Some(9), Some(4)), Some(100.0));
        assert_eq!(used_pct(None, Some(4)), None);
        assert_eq!(used_pct(Some(1), None), None);
        // A host with no swap is not a host whose swap is 0% full.
        assert_eq!(used_pct(Some(0), Some(0)), None);
        assert_eq!(clamp_pct(Some(120.0)), Some(100.0));
        assert_eq!(clamp_pct(Some(-3.0)), Some(0.0));
        assert_eq!(clamp_pct(Some(f64::NAN)), None);
        assert_eq!(clamp_pct(None), None);
        assert_eq!(meter_text(None, "d"), "not reported — d");
        assert_eq!(meter_text(Some(45.4), "d"), "45% — d");
    }

    #[test]
    fn a_meter_is_warn_from_70_and_crit_from_90() {
        assert_eq!(severity(69.9), Severity::Ok);
        assert_eq!(severity(70.0), Severity::Warn);
        assert_eq!(severity(89.9), Severity::Warn);
        assert_eq!(severity(90.0), Severity::Crit);
    }

    #[test]
    fn bytes_and_uptimes_read_short() {
        assert_eq!(format_bytes(None), "—");
        assert_eq!(format_bytes(Some(0)), "0 B");
        assert_eq!(format_bytes(Some(1023)), "1023 B");
        assert_eq!(format_bytes(Some(1024)), "1.0 KiB");
        assert_eq!(format_bytes(Some(16_729_000_000)), "15.6 GiB");
        assert_eq!(format_uptime(None), "—");
        assert_eq!(format_uptime(Some(45)), "45s");
        assert_eq!(format_uptime(Some(720)), "12m");
        assert_eq!(format_uptime(Some(4 * 3600 + 12 * 60)), "4h 12m");
        assert_eq!(format_uptime(Some(3 * 86_400 + 4 * 3600)), "3d 4h");
    }

    #[test]
    fn the_models_resident_bytes_add_up() {
        let m = |b| LoadedModel {
            name: "m".into(),
            kind: "stt".into(),
            resident_bytes: b,
            state: "ready".into(),
        };
        assert_eq!(total_resident_bytes(&[m(1), m(2)]), 3);
        assert_eq!(total_resident_bytes(&[]), 0);
    }

    #[test]
    fn a_port_is_a_whole_number_in_range_or_blank() {
        assert_eq!(port_error(""), None);
        assert_eq!(port_error("7770"), None);
        assert_eq!(port_error("1"), None);
        assert_eq!(port_error("65535"), None);
        assert_eq!(
            port_error("0").as_deref(),
            Some("must be between 1 and 65535")
        );
        assert_eq!(
            port_error("65536").as_deref(),
            Some("must be between 1 and 65535")
        );
        assert_eq!(port_error("-1").as_deref(), Some("not a whole number"));
        assert_eq!(port_error("80.5").as_deref(), Some("not a whole number"));
        assert_eq!(
            port_error("99999999999").as_deref(),
            Some("must be between 1 and 65535")
        );
    }

    #[test]
    fn hosts_are_split_on_lines_and_commas_and_must_be_bare() {
        assert_eq!(
            parse_hosts("A.local, b.local\nc.local  "),
            ["a.local", "b.local", "c.local"]
        );
        assert!(parse_hosts("  ").is_empty());
        assert_eq!(hosts_error("a.local"), None);
        assert_eq!(
            hosts_error("ok.local\nhttp://x").as_deref(),
            Some("http://x: give a bare hostname, no scheme, path or port")
        );
        assert!(hosts_error("a:80").is_some());
        assert!(hosts_error("a/b").is_some());
    }

    #[test]
    fn a_save_sends_only_what_changed_under_the_config_keys() {
        let st = stored(Some(7771), Some(&["a.local"]), Some(true));
        let same = draft_from(&st);
        assert!(!is_dirty(&st, &same));
        assert!(changed_serve(&st, &same).is_empty());
        let mut d = same.clone();
        d.port = "8000".to_string();
        d.bools[1] = true;
        assert_eq!(
            changed_serve(&st, &d),
            HashMap::from([
                (config::SERVE_PORT.to_string(), Some(json!(8000))),
                (config::SERVE_WATCH_TODO.to_string(), Some(json!(true))),
            ])
        );
        // A blank port and an empty host list remove their keys.
        let mut d = same.clone();
        d.port = String::new();
        d.hosts = "  ".to_string();
        assert_eq!(
            changed_serve(&st, &d),
            HashMap::from([
                (config::SERVE_PORT.to_string(), None),
                (config::SERVE_ALLOW_HOST.to_string(), None),
            ])
        );
        // Turning an unset switch to its default shown is no change; flipping is.
        let blank = stored(None, None, None);
        let mut d = draft_from(&blank);
        assert!(!d.bools[0]);
        assert!(d.bools[5], "time workflows are on by default");
        d.bools[5] = false;
        assert_eq!(
            changed_serve(&blank, &d),
            HashMap::from([(
                config::SERVE_WATCH_WORKFLOWS.to_string(),
                Some(json!(false))
            )])
        );
    }

    #[test]
    fn a_refused_box_is_dirty_and_sends_nothing() {
        let st = stored(None, None, None);
        let mut d = draft_from(&st);
        d.port = "0".to_string();
        assert!(is_dirty(&st, &d));
        assert!(!is_savable(&d));
        assert!(changed_serve(&st, &d).is_empty());
    }

    #[test]
    fn a_flag_is_named_as_on_the_command_line() {
        assert_eq!(flag_name("lan"), "--lan");
        assert_eq!(flag_name("watch_queue"), "--watch-queue");
        assert_eq!(flag_name("allow_host"), "--allow-host");
    }

    #[test]
    fn serves_answer_gives_the_effective_values_the_flags_and_the_restart_notice() {
        let v = json!({
            "port": {"value": null, "default": 7770, "effective": 7771, "flag": 7771},
            "lan": {"value": null, "default": false, "effective": false, "flag": null},
            "allow_host": {"value": null, "default": [], "effective": ["x"], "flag": ["x"]},
            "watch_queue": {"value": true, "default": false, "effective": true, "flag": true},
            "watch_inbox": {"value": null, "default": false, "effective": false, "flag": null},
            "watch_cost": {"value": null, "default": false, "effective": false, "flag": null},
            "watch_retro": {"value": null, "default": false, "effective": false, "flag": null},
            "watch_workflows": {"value": null, "default": true, "effective": true, "flag": null},
            "restart_required": true
        });
        let i = parse_info(&v);
        assert_eq!(i.port_effective, Some(7771));
        assert_eq!(i.port_flag, Some(7771));
        assert_eq!(i.hosts_flag, Some(vec!["x".to_string()]));
        assert_eq!(i.flags[1], Some(true));
        assert_eq!(i.flags[0], None);
        assert_eq!(i.defaults[5], Some(true));
        assert!(i.restart_required);
        assert!(!parse_info(&json!({})).restart_required);
    }
}
