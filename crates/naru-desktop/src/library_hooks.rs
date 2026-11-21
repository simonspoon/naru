//! The Library's hook registrations (task 2964), the port of
//! `LibraryView.tsx`'s `LibraryHookSwitch`, `LibraryHookPanel` and
//! `LibraryOrphanHooks`: a hook row's `registered: …` badge, its one-click
//! on/off (only for a hook whose header declares `# naru-hook:` lines), the
//! `hooks` panel (where it is registered, `disable` per registration, and an
//! event + matcher form to add one), and the "Hooks outside .claude/hooks"
//! section with its `adopt`.
//!
//! The pure parts are ports of `libraryHooks.ts`, unit tested below. Every
//! read and write is the `core::library` call the API handler makes
//! (`hook_registrations`, `register_hook`, `unregister_hook`, `orphan_hooks`,
//! `adopt_hook`, and `fork_builtin` when `hooks` is pressed on an unshadowed
//! built-in, as the page forks it). A user-scope hook registers into
//! `$HOME/.claude/settings.json`, as the web page does.

use crate::library::{META, act, group, item_key, pill, slug};
use crate::panels::tagged;
use crate::prefs::{button, error_label, label, line_input, muted};
use crate::{Main, theme};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, IntoElement, ParentElement, Role,
    StatefulInteractiveElement, Styled, Subscription, WeakEntity, Window, div, px,
};
use gpui_component::input::{InputEvent, InputState};
use naru::core::library as core_library;
use naru::core::{LibraryHookRegistration, LibraryHookStatus, LibraryOrphanHook};
use naru::core::{LibraryItem, LibraryKind, LibraryScope, Project};
use std::collections::{HashMap, HashSet};

// --- pure: libraryHooks.ts ---------------------------------------------------

/// What the row's switch says it does: the hook's declared registrations, or
/// `None` when it declares none (no switch; the panel's form instead).
pub fn defaults_label(status: &LibraryHookStatus) -> Option<String> {
    if status.defaults.is_empty() {
        return None;
    }
    Some(
        status
            .defaults
            .iter()
            .map(|d| registration_label(&d.event, &d.matcher))
            .collect::<Vec<_>>()
            .join(", "),
    )
}

/// How one matcher reads in a sentence: `None` for the default `*`, `no
/// matcher` for a hand-edited blank one.
pub fn matcher_text(matcher: &str) -> Option<String> {
    if matcher == core_library::DEFAULT_HOOK_MATCHER {
        return None;
    }
    Some(if matcher.trim().is_empty() {
        "no matcher".to_string()
    } else {
        matcher.to_string()
    })
}

/// The event alone, or the event and the matcher that narrows it.
pub fn registration_label(event: &str, matcher: &str) -> String {
    match matcher_text(matcher) {
        None => event.to_string(),
        Some(m) => format!("{event} ({m})"),
    }
}

/// The registrations deduplicated on the whole triple and ordered by the
/// server's event vocabulary (an unknown event last), then matcher, then
/// command.
pub fn display_registrations(status: &LibraryHookStatus) -> Vec<LibraryHookRegistration> {
    let mut seen = HashSet::new();
    let mut out: Vec<LibraryHookRegistration> = status
        .registrations
        .iter()
        .filter(|r| seen.insert((r.event.clone(), r.matcher.clone(), r.command.clone())))
        .cloned()
        .collect();
    let rank = |event: &str| {
        status
            .events
            .iter()
            .position(|e| e == event)
            .unwrap_or(status.events.len())
    };
    out.sort_by(|a, b| {
        rank(&a.event)
            .cmp(&rank(&b.event))
            .then_with(|| a.event.cmp(&b.event))
            .then_with(|| a.matcher.cmp(&b.matcher))
            .then_with(|| a.command.cmp(&b.command))
    });
    out
}

/// The row's badge: `not registered`, or `registered: <places>` deduplicated
/// on `(event, matcher)`.
pub fn hook_badge_label(status: &LibraryHookStatus) -> String {
    let mut places: Vec<String> = Vec::new();
    for reg in display_registrations(status) {
        let label = registration_label(&reg.event, &reg.matcher);
        if !places.contains(&label) {
            places.push(label);
        }
    }
    if places.is_empty() {
        "not registered".to_string()
    } else {
        format!("registered: {}", places.join(", "))
    }
}

/// Why the server would refuse this matcher (judged trimmed, in bytes, as
/// `validate_matcher` measures it), or `None`.
pub fn matcher_error(matcher: &str) -> Option<String> {
    let trimmed = matcher.trim();
    let bytes = trimmed.len();
    if bytes > core_library::HOOK_MATCHER_MAX {
        return Some(format!(
            "matcher is {bytes} bytes; the limit is {}",
            core_library::HOOK_MATCHER_MAX
        ));
    }
    if trimmed.contains(['\n', '\r']) {
        return Some("matcher may not contain a newline".to_string());
    }
    None
}

/// Why the enable form cannot be submitted: an event must be chosen.
pub fn enable_error(event: &str, matcher: &str) -> Option<String> {
    if event.is_empty() {
        return Some("choose an event".to_string());
    }
    matcher_error(matcher)
}

/// What the register call sends: the trimmed matcher, or `None` for a blank
/// one so the server applies its own default.
pub fn matcher_payload(matcher: &str) -> Option<String> {
    let trimmed = matcher.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

/// Every settings file the orphan section reads: the user's, then each
/// project with a `local_path`.
pub fn orphan_scopes_for(projects: &[Project]) -> Vec<(LibraryScope, Option<i64>)> {
    std::iter::once((LibraryScope::User, None))
        .chain(
            projects
                .iter()
                .filter(|p| p.local_path.as_deref().is_some_and(|l| !l.is_empty()))
                .map(|p| (LibraryScope::Project, Some(p.id))),
        )
        .collect()
}

/// A stable key for one orphan row: the same script from two scopes is two.
pub fn orphan_key(row: &LibraryOrphanHook) -> String {
    format!(
        "{}:{}:{}",
        row.scope.as_str(),
        row.project_id.map(|p| p.to_string()).unwrap_or_default(),
        row.path
    )
}

/// `user`, or `project · <name>` (the id when the list does not name it).
pub fn orphan_scope_label(row: &LibraryOrphanHook, projects: &[Project]) -> String {
    if row.scope == LibraryScope::User {
        return "user".to_string();
    }
    let name = projects
        .iter()
        .find(|p| Some(p.id) == row.project_id)
        .map(|p| p.name.clone())
        .or_else(|| row.project_id.map(|p| p.to_string()))
        .unwrap_or_else(|| "?".to_string());
    format!("project · {name}")
}

/// Why `adopt` is disabled, or `None`.
pub fn orphan_adopt_disabled_reason(row: &LibraryOrphanHook) -> Option<String> {
    if !row.exists {
        return Some("missing on disk".to_string());
    }
    row.conflict.clone()
}

/// What the press does, in a sentence.
pub fn orphan_adopt_label(row: &LibraryOrphanHook) -> String {
    let what = if row.registrations.len() == 1 {
        "its command".to_string()
    } else {
        format!("{} commands", row.registrations.len())
    };
    format!("move to .claude/hooks/{} and rewrite {what}", row.name)
}

// --- state -------------------------------------------------------------------

/// The `hooks` panel under one row.
struct Panel {
    key: String,
    /// `""` until an event is chosen.
    event: String,
    matcher: Entity<InputState>,
    pending: bool,
    error: Option<String>,
    _sub: Subscription,
}

/// What the Library holds for hooks.
#[derive(Default)]
pub struct Hooks {
    /// Each hook row's registration, by item key; a row whose settings file
    /// could not be read is absent.
    statuses: HashMap<String, LibraryHookStatus>,
    loading: bool,
    seq: u64,
    orphans: Vec<LibraryOrphanHook>,
    panel: Option<Panel>,
    /// The row whose switch is mid-write.
    switching: Option<String>,
    /// The built-in row `hooks` is forking.
    forking: Option<String>,
    /// The orphan being adopted, by [`orphan_key`].
    adopting: Option<String>,
    /// The last failed write, with the row (item key or orphan key) it is
    /// shown under.
    error: Option<(String, String)>,
}

impl Hooks {
    /// The registration of the row with key `key`, once read.
    pub fn status(&self, key: &str) -> Option<&LibraryHookStatus> {
        self.statuses.get(key)
    }

    pub fn orphans(&self) -> &[LibraryOrphanHook] {
        &self.orphans
    }

    /// The key of the row whose panel is open.
    pub fn panel_key(&self) -> Option<&str> {
        self.panel.as_ref().map(|p| p.key.as_str())
    }
}

impl Main {
    /// Reads every hook row's registration and the orphan hooks, after the
    /// list loads.
    pub(crate) fn load_library_hooks(&mut self, window: &Window, cx: &mut Context<Self>) {
        let items: Vec<LibraryItem> = self
            .library
            .items()
            .iter()
            .filter(|i| i.kind == LibraryKind::Hook)
            .cloned()
            .collect();
        let h = &mut self.library.hooks;
        h.seq += 1;
        h.loading = true;
        let seq = h.seq;
        self.db_call(
            window,
            cx,
            move |store| {
                let statuses: HashMap<String, LibraryHookStatus> = items
                    .iter()
                    .filter_map(|i| {
                        core_library::hook_registrations(store, i)
                            .ok()
                            .map(|s| (item_key(i), s))
                    })
                    .collect();
                // The projects are read here, not from the app's cached list,
                // which a project made a moment ago may not have reached yet.
                // A scope whose settings file cannot be read is dropped, not
                // the whole section (`loadOrphanHooks`).
                let scopes = orphan_scopes_for(&store.list_projects()?);
                let orphans: Vec<LibraryOrphanHook> = scopes
                    .iter()
                    .flat_map(|&(scope, pid)| {
                        core_library::orphan_hooks(store, scope, pid).unwrap_or_default()
                    })
                    .collect();
                Ok((statuses, orphans))
            },
            move |this, answer, _, cx| {
                let h = &mut this.library.hooks;
                if h.seq == seq {
                    h.loading = false;
                    if let Ok((statuses, orphans)) = answer {
                        h.statuses = statuses;
                        h.orphans = orphans;
                    }
                }
                cx.notify();
            },
        );
    }

    /// `hooks` on a row: opens or closes its panel; on an unshadowed built-in
    /// it forks it first and opens the panel on the fork (`toggleHooks`).
    fn toggle_hook_panel(&mut self, key: String, window: &mut Window, cx: &mut Context<Self>) {
        self.library.hooks.error = None;
        if self.library.hooks.panel_key() == Some(key.as_str()) {
            self.library.hooks.panel = None;
            cx.notify();
            return;
        }
        let Some(item) = self.library.find(&key).cloned() else {
            return;
        };
        if item.id.is_some() {
            self.open_hook_panel(key, window, cx);
            return;
        }
        if self.library.hooks.forking.is_some() {
            return;
        }
        self.library.hooks.forking = Some(key.clone());
        cx.notify();
        self.db_call(
            window,
            cx,
            move |store| {
                core_library::fork_builtin(
                    store,
                    item.builtin_id.as_deref().unwrap_or_default(),
                    &item.body,
                    Some(item.export_command),
                )
            },
            move |this, created, window, cx| {
                this.library.hooks.forking = None;
                match created {
                    Ok(created) => {
                        // The fork's status arrives with the reload below.
                        this.library.hooks.loading = true;
                        this.open_hook_panel(item_key(&created), window, cx)
                    }
                    Err(e) => this.library.hooks.error = Some((key, e)),
                }
                this.load_library(window, cx);
                cx.notify();
            },
        );
    }

    fn open_hook_panel(&mut self, key: String, window: &mut Window, cx: &mut Context<Self>) {
        let matcher =
            cx.new(|cx| InputState::new(window, cx).placeholder("matcher — blank for every tool"));
        let sub = cx.subscribe(&matcher, |_, _, _: &InputEvent, cx| cx.notify());
        self.library.hooks.panel = Some(Panel {
            key,
            event: String::new(),
            matcher,
            pending: false,
            error: None,
            _sub: sub,
        });
        cx.notify();
    }

    fn choose_hook_event(&mut self, event: String, cx: &mut Context<Self>) {
        if let Some(p) = self.library.hooks.panel.as_mut() {
            p.event = event;
            cx.notify();
        }
    }

    /// The row's on/off: on registers every declared registration (`event`
    /// omitted), off removes every registration of it.
    fn flip_hook(&mut self, key: String, window: &Window, cx: &mut Context<Self>) {
        let (Some(item), Some(status)) = (
            self.library.find(&key).cloned(),
            self.library.hooks.status(&key),
        ) else {
            return;
        };
        if self.library.hooks.switching.is_some() {
            return;
        }
        let on = status.registered;
        self.library.hooks.switching = Some(key.clone());
        self.library.hooks.error = None;
        cx.notify();
        self.db_call(
            window,
            cx,
            move |store| {
                if on {
                    core_library::unregister_hook(store, &item, None, None)
                } else {
                    core_library::register_hook(store, &item, None, None)
                }
            },
            move |this, done, window, cx| {
                this.library.hooks.switching = None;
                if let Err(e) = done {
                    this.library.hooks.error = Some((key, e));
                }
                this.load_library_hooks(window, cx);
                cx.notify();
            },
        );
    }

    /// The panel's `enable`: registers the chosen event and matcher.
    fn enable_hook(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(p) = self.library.hooks.panel.as_ref() else {
            return;
        };
        let matcher = p.matcher.read(cx).value().to_string();
        if p.pending || enable_error(&p.event, &matcher).is_some() {
            return;
        }
        let Some(item) = self.library.find(&p.key).cloned() else {
            return;
        };
        let (key, event) = (p.key.clone(), p.event.clone());
        let payload = matcher_payload(&matcher);
        self.hook_write(
            key,
            true,
            move |store| {
                core_library::register_hook(store, &item, Some(&event), payload.as_deref())
            },
            window,
            cx,
        );
    }

    /// A registration's `disable`.
    fn disable_hook(
        &mut self,
        event: String,
        matcher: String,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = self.library.hooks.panel.as_ref() else {
            return;
        };
        let Some(item) = self.library.find(&p.key).cloned() else {
            return;
        };
        if p.pending {
            return;
        }
        let key = p.key.clone();
        self.hook_write(
            key,
            false,
            move |store| core_library::unregister_hook(store, &item, Some(&event), Some(&matcher)),
            window,
            cx,
        );
    }

    /// Runs one panel write; a success clears the form when `reset`.
    fn hook_write(
        &mut self,
        key: String,
        reset: bool,
        call: impl FnOnce(&mut naru::core::Store) -> naru::core::Result<LibraryHookStatus>
        + Send
        + 'static,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(p) = self.library.hooks.panel.as_mut() {
            p.pending = true;
            p.error = None;
        }
        cx.notify();
        self.db_call(window, cx, call, move |this, done, window, cx| {
            if let Some(p) = this.library.hooks.panel.as_mut()
                && p.key == key
            {
                p.pending = false;
                match done {
                    Ok(_) if reset => {
                        p.event.clear();
                        p.matcher.update(cx, |i, cx| i.set_value("", window, cx));
                    }
                    Ok(_) => {}
                    Err(e) => p.error = Some(e),
                }
            }
            this.load_library_hooks(window, cx);
            cx.notify();
        });
    }

    /// `adopt` on an orphan: moves the script into `.claude/hooks/`, rewrites
    /// its commands and creates the row.
    fn adopt_orphan(&mut self, row: LibraryOrphanHook, window: &Window, cx: &mut Context<Self>) {
        if self.library.hooks.adopting.is_some() || orphan_adopt_disabled_reason(&row).is_some() {
            return;
        }
        let key = orphan_key(&row);
        self.library.hooks.adopting = Some(key.clone());
        self.library.hooks.error = None;
        cx.notify();
        self.db_call(
            window,
            cx,
            move |store| core_library::adopt_hook(store, row.scope, row.project_id, &row.path),
            move |this, done, window, cx| {
                this.library.hooks.adopting = None;
                if let Err(e) = done {
                    this.library.hooks.error = Some((key, e));
                }
                this.load_library(window, cx);
                cx.notify();
            },
        );
    }
}

// --- rendering ---------------------------------------------------------------

/// `.gest-switch`: a 2.2rem × 1.2rem pill, `--surface-raised` off and
/// `--green` on, with a .9rem `--text-h` knob.
fn track(on: bool, cx: &App) -> gpui::Div {
    let p = theme::palette(cx);
    div()
        .flex_none()
        .w(px(35.2))
        .h(px(19.2))
        .p(px(2.4))
        .rounded(theme::tokens::RADIUS_PILL)
        .bg(if on { p.green } else { p.surface_raised })
        .flex()
        .when(on, |d| d.justify_end())
        .child(
            div()
                .w(px(14.4))
                .h(px(14.4))
                .rounded(theme::tokens::RADIUS_PILL)
                .bg(p.text_h),
        )
}

/// The switch and the `registered: …` badge in a hook row's head.
pub(crate) fn head(
    main: &WeakEntity<Main>,
    state: &Main,
    item: &LibraryItem,
    cx: &App,
) -> Vec<AnyElement> {
    let hooks = &state.library.hooks;
    let key = item_key(item);
    let Some(status) = hooks.status(&key) else {
        return Vec::new();
    };
    let id = format!("library-item-{}", slug(item));
    let p = theme::palette(cx).clone();
    let mut out = Vec::new();
    if let Some(declared) = defaults_label(status) {
        let on = status.registered;
        let busy = hooks.switching.is_some();
        let aria = format!(
            "{} {}: {}",
            if on { "Turn off" } else { "Turn on" },
            item.name,
            if on { "on" } else { "off" }
        );
        let k = key.clone();
        out.push(
            div()
                .flex_shrink(100.)
                .min_w(px(0.))
                .flex()
                .items_center()
                .gap(px(6.4))
                .child(
                    tagged(format!("{id}-hook-switch"), aria)
                        .role(Role::Switch)
                        .flex_none()
                        .cursor_pointer()
                        .when(busy, |d| d.opacity(0.5))
                        .child(track(on, cx))
                        .on_click(act(main, move |m, window, cx| {
                            m.flip_hook(k.clone(), window, cx)
                        })),
                )
                .child(
                    label(
                        &format!("{id}-hook-state"),
                        format!("{} · {declared}", if on { "on" } else { "off" }),
                    )
                    .min_w(px(0.))
                    .max_w(px(384.))
                    .truncate()
                    .text_size(META)
                    .text_color(p.muted),
                )
                .into_any_element(),
        );
    }
    out.push(
        pill(label(&format!("{id}-hook-badge"), hook_badge_label(status)))
            .flex_shrink(1.)
            .min_w(px(0.))
            .max_w(px(384.))
            .truncate()
            .bg(p.surface_raised)
            .text_color(p.cyan)
            .into_any_element(),
    );
    out
}

/// The `hooks` button in a hook row's actions.
pub(crate) fn action(
    main: &WeakEntity<Main>,
    state: &Main,
    item: &LibraryItem,
    cx: &App,
) -> Option<AnyElement> {
    if item.kind != LibraryKind::Hook {
        return None;
    }
    let hooks = &state.library.hooks;
    let key = item_key(item);
    let forking = hooks.forking.as_ref() == Some(&key);
    let shown = hooks.panel_key() == Some(key.as_str());
    let text = if forking {
        "forking…"
    } else if shown {
        "hide hooks"
    } else {
        "hooks"
    };
    Some(
        button(
            format!("library-item-{}-hooks", slug(item)),
            text,
            shown,
            !forking,
            cx,
        )
        .on_click(act(main, move |m, window, cx| {
            m.toggle_hook_panel(key.clone(), window, cx)
        }))
        .into_any_element(),
    )
}

/// What opens under a hook row: a failed fork/switch, and the panel.
pub(crate) fn under(
    main: &WeakEntity<Main>,
    state: &Main,
    item: &LibraryItem,
    cx: &App,
) -> Vec<AnyElement> {
    let hooks = &state.library.hooks;
    let key = item_key(item);
    let id = format!("library-item-{}", slug(item));
    let mut out = Vec::new();
    if let Some((k, e)) = &hooks.error
        && *k == key
    {
        out.push(error_label(&format!("{id}-hook-error"), e.clone(), cx).into_any_element());
    }
    if let Some(panel) = hooks.panel.as_ref().filter(|p| p.key == key) {
        out.push(match hooks.status(&key) {
            Some(status) => panel_view(main, panel, status, cx),
            None if hooks.loading => muted("Loading…", cx).into_any_element(),
            None => {
                muted("The registration for this hook could not be read.", cx).into_any_element()
            }
        });
    }
    out
}

/// `.library-hooks`: where the hook is registered, each registration with
/// `disable`, and the enable form.
fn panel_view(
    main: &WeakEntity<Main>,
    panel: &Panel,
    status: &LibraryHookStatus,
    cx: &App,
) -> AnyElement {
    let p = theme::palette(cx).clone();
    let small = |id: &str, text: String| {
        label(id, text)
            .text_size(META)
            .text_color(p.muted)
            .min_w(px(0.))
    };
    let regs = display_registrations(status);
    let list: AnyElement = if regs.is_empty() {
        small(
            "library-hook-none",
            "Not registered — the file is in your library, but Claude Code never runs it."
                .to_string(),
        )
        .into_any_element()
    } else {
        div()
            .flex()
            .flex_col()
            .children(regs.into_iter().enumerate().map(|(n, reg)| {
                let (event, matcher) = (reg.event.clone(), reg.matcher.clone());
                div()
                    .flex()
                    .items_center()
                    .gap(theme::tokens::SPACE_0_5)
                    .py(px(3.2))
                    .child(
                        label(&format!("library-hook-reg-{n}"), reg.event.clone())
                            .flex_none()
                            .font_family(theme::tokens::FONT_MONO)
                            .text_color(p.cyan),
                    )
                    .child(
                        small(
                            &format!("library-hook-reg-{n}-matcher"),
                            format!(
                                "matcher {}",
                                matcher_text(&reg.matcher).unwrap_or(reg.matcher.clone())
                            ),
                        )
                        .flex_shrink(1.)
                        .max_w(gpui::relative(0.4))
                        .truncate(),
                    )
                    .child(
                        small(
                            &format!("library-hook-reg-{n}-command"),
                            reg.command.clone(),
                        )
                        .flex_1()
                        .truncate()
                        .font_family(theme::tokens::FONT_MONO),
                    )
                    .child(
                        button(
                            format!("library-hook-reg-{n}-disable"),
                            "disable",
                            false,
                            !panel.pending,
                            cx,
                        )
                        .on_click(act(main, move |m, window, cx| {
                            m.disable_hook(event.clone(), matcher.clone(), window, cx)
                        })),
                    )
            }))
            .into_any_element()
    };
    let matcher = panel.matcher.read(cx).value().to_string();
    let invalid = enable_error(&panel.event, &matcher);
    let events = status.events.iter().map(|e| {
        let event = e.clone();
        button(
            format!("library-hook-event-{e}"),
            e,
            panel.event == *e,
            true,
            cx,
        )
        .on_click(act(main, move |m, _, cx| {
            m.choose_hook_event(event.clone(), cx)
        }))
    });
    group("library-hooks-panel", "Hook registrations")
        .mt(theme::tokens::SPACE_0_75)
        .p(theme::tokens::SPACE_0_75)
        .rounded(theme::tokens::RADIUS_MD)
        .bg(p.bg)
        .flex()
        .flex_col()
        .gap(theme::tokens::SPACE_0_5)
        .child(small(
            "library-hook-where",
            format!(
                "Registered in {} as {}",
                status.settings_path, status.command
            ),
        ))
        .child(list)
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(theme::tokens::SPACE_0_5)
                .child(small("library-hook-event-label", "Event".to_string()))
                .children(events),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(theme::tokens::SPACE_0_5)
                .child(
                    line_input("library-hook-matcher", "Hook matcher", &panel.matcher)
                        .flex_1()
                        .min_w(px(0.)),
                )
                .child(
                    button(
                        "library-hook-enable".to_string(),
                        if panel.pending { "saving…" } else { "enable" },
                        false,
                        !panel.pending && invalid.is_none(),
                        cx,
                    )
                    .on_click(act(main, |m, window, cx| m.enable_hook(window, cx))),
                ),
        )
        .when_some(invalid.filter(|_| !panel.event.is_empty()), |d, e| {
            d.child(error_label("library-hook-invalid", e, cx))
        })
        .when_some(panel.error.clone(), |d, e| {
            d.child(error_label("library-hook-error", e, cx))
        })
        .into_any_element()
}

/// "Hooks outside .claude/hooks": every orphan with its `adopt`, or `None`
/// when there are none.
pub(crate) fn orphans(main: &WeakEntity<Main>, state: &Main, cx: &App) -> Option<AnyElement> {
    let hooks = &state.library.hooks;
    if hooks.orphans.is_empty() {
        return None;
    }
    let projects = state.project_list();
    let p = theme::palette(cx).clone();
    let small = |id: &str, text: String| {
        label(id, text)
            .text_size(META)
            .text_color(p.muted)
            .min_w(px(0.))
    };
    let rows = hooks.orphans.iter().enumerate().map(|(n, row)| {
        let id = format!("library-orphan-{n}");
        let key = orphan_key(row);
        let disabled = orphan_adopt_disabled_reason(row);
        let adopting = hooks.adopting.as_ref() == Some(&key);
        let r = row.clone();
        let head = div()
            .flex_1()
            .min_w(px(0.))
            .overflow_hidden()
            .flex()
            .items_center()
            .gap(theme::tokens::SPACE_0_5)
            .child(
                label(&format!("{id}-name"), row.name.clone())
                    .flex_none()
                    .text_color(p.cyan),
            )
            .child(small(&format!("{id}-scope"), orphan_scope_label(row, projects)).flex_none())
            .child(
                small(&format!("{id}-path"), row.path.clone())
                    .flex_1()
                    .truncate(),
            )
            .when(!row.exists, |d| {
                d.child(
                    pill(label(
                        &format!("{id}-missing"),
                        "missing on disk".to_string(),
                    ))
                    .flex_none()
                    .bg(p.surface_raised)
                    .text_color(p.red)
                    .border_color(p.red),
                )
            });
        let adopt = button(
            format!("{id}-adopt"),
            if adopting { "adopting…" } else { "adopt" },
            false,
            disabled.is_none() && !adopting,
            cx,
        )
        .on_click(act(main, move |m, window, cx| {
            m.adopt_orphan(r.clone(), window, cx)
        }));
        let regs = row.registrations.iter().enumerate().map(|(i, reg)| {
            div()
                .flex()
                .items_center()
                .gap(theme::tokens::SPACE_0_5)
                .py(px(3.2))
                .child(
                    label(
                        &format!("{id}-reg-{i}"),
                        registration_label(&reg.event, &reg.matcher),
                    )
                    .flex_none()
                    .font_family(theme::tokens::FONT_MONO)
                    .text_color(p.cyan),
                )
                .child(
                    small(&format!("{id}-reg-{i}-command"), reg.command.clone())
                        .flex_1()
                        .truncate()
                        .font_family(theme::tokens::FONT_MONO),
                )
        });
        let error = hooks
            .error
            .as_ref()
            .filter(|(k, _)| *k == key)
            .map(|(_, e)| error_label(&format!("{id}-error"), e.clone(), cx));
        crate::library::card(group(&id, &row.name), cx)
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(theme::tokens::SPACE_0_75)
                    .child(head)
                    .child(div().flex_none().child(adopt)),
            )
            .child(div().mt(px(6.4)).flex().flex_col().children(regs))
            .when_some(disabled, |d, why| {
                d.child(small(&format!("{id}-reason"), why).mt(px(6.4)))
            })
            .children(error)
    });
    Some(
        group("library-orphans", "Hooks outside .claude/hooks")
            .flex()
            .flex_col()
            .gap_2()
            .child(
                label(
                    "library-orphans-title",
                    "Hooks outside .claude/hooks".to_string(),
                )
                .text_size(theme::tokens::TEXT_SM)
                .text_color(p.muted),
            )
            .child(div().text_color(p.muted).child(crate::prefs::code_text(
                "These scripts are wired in a `settings.json` but live outside \
                 `.claude/hooks/`, so the library cannot see them. Adopting one moves the \
                 script in and rewrites the command(s) naming it; nothing moves until you press.",
                p.muted,
                cx,
            )))
            .children(rows)
            .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use naru::core::LibraryHookDefault;

    fn reg(event: &str, matcher: &str, command: &str) -> LibraryHookRegistration {
        LibraryHookRegistration {
            event: event.into(),
            matcher: matcher.into(),
            command: command.into(),
        }
    }

    fn status(regs: Vec<LibraryHookRegistration>) -> LibraryHookStatus {
        LibraryHookStatus {
            item_id: Some(1),
            name: "x.sh".into(),
            settings_path: "/h/.claude/settings.json".into(),
            command: "/h/.claude/hooks/x.sh".into(),
            registered: !regs.is_empty(),
            executable: None,
            registrations: regs,
            defaults: Vec::new(),
            events: vec!["PreToolUse".into(), "PostToolUse".into(), "Stop".into()],
        }
    }

    #[test]
    fn the_badge_reads_where_the_hook_fires_deduplicated_in_event_order() {
        assert_eq!(hook_badge_label(&status(vec![])), "not registered");
        let s = status(vec![
            reg("Stop", "*", "a"),
            reg("PreToolUse", "Bash", "a"),
            reg("PreToolUse", "Bash", "b"),
            reg("Stop", "*", "a"),
            reg("Custom", "", "a"),
        ]);
        assert_eq!(
            hook_badge_label(&s),
            "registered: PreToolUse (Bash), Stop, Custom (no matcher)"
        );
        // The triple dedupes; two commands under one group stay two rows.
        let shown: Vec<_> = display_registrations(&s)
            .into_iter()
            .map(|r| (r.event, r.command))
            .collect();
        assert_eq!(
            shown,
            [
                ("PreToolUse".to_string(), "a".to_string()),
                ("PreToolUse".to_string(), "b".to_string()),
                ("Stop".to_string(), "a".to_string()),
                ("Custom".to_string(), "a".to_string()),
            ]
        );
    }

    #[test]
    fn the_switch_names_the_declared_registrations_or_is_absent() {
        let mut s = status(vec![]);
        assert_eq!(defaults_label(&s), None);
        s.defaults = vec![
            LibraryHookDefault {
                event: "Stop".into(),
                matcher: "*".into(),
            },
            LibraryHookDefault {
                event: "PreToolUse".into(),
                matcher: "Bash|Write".into(),
            },
        ];
        assert_eq!(
            defaults_label(&s).as_deref(),
            Some("Stop, PreToolUse (Bash|Write)")
        );
    }

    #[test]
    fn the_enable_form_refuses_what_the_server_refuses() {
        assert_eq!(enable_error("", "").as_deref(), Some("choose an event"));
        assert_eq!(enable_error("Stop", "  Bash  "), None);
        assert_eq!(
            enable_error("Stop", "a\nb").as_deref(),
            Some("matcher may not contain a newline")
        );
        // Bytes, not chars: 100 × "é" is 200 bytes (fine), 101 is 202.
        assert_eq!(matcher_error(&"é".repeat(100)), None);
        assert_eq!(
            matcher_error(&"é".repeat(101)).as_deref(),
            Some("matcher is 202 bytes; the limit is 200")
        );
        assert_eq!(matcher_payload("  "), None);
        assert_eq!(matcher_payload(" Bash ").as_deref(), Some("Bash"));
    }

    fn project(id: i64, name: &str, local_path: Option<&str>) -> Project {
        Project {
            id,
            name: name.into(),
            description: None,
            root_commit: None,
            local_path: local_path.map(String::from),
            archived: false,
            sort_order: id as f64,
            parent_id: None,
            shared_notebook: false,
            previous_paths: Vec::new(),
            run_profile: None,
        }
    }

    fn orphan(scope: LibraryScope, project_id: Option<i64>, exists: bool) -> LibraryOrphanHook {
        LibraryOrphanHook {
            scope,
            project_id,
            settings_path: "/p/.claude/settings.json".into(),
            path: "/p/scripts/guard.sh".into(),
            exists,
            name: "guard.sh".into(),
            registrations: vec![reg("Stop", "*", "/p/scripts/guard.sh")],
            conflict: None,
        }
    }

    #[test]
    fn orphans_are_read_per_settings_file_and_explain_their_adopt() {
        let projects = vec![
            project(1, "one", Some("/p")),
            project(2, "two", None),
            project(3, "three", Some("")),
        ];
        assert_eq!(
            orphan_scopes_for(&projects),
            [(LibraryScope::User, None), (LibraryScope::Project, Some(1))]
        );
        let row = orphan(LibraryScope::Project, Some(1), true);
        assert_eq!(orphan_scope_label(&row, &projects), "project · one");
        assert_eq!(orphan_key(&row), "project:1:/p/scripts/guard.sh");
        assert_eq!(orphan_adopt_disabled_reason(&row), None);
        assert_eq!(
            orphan_adopt_label(&row),
            "move to .claude/hooks/guard.sh and rewrite its command"
        );
        let gone = orphan(LibraryScope::User, None, false);
        assert_eq!(orphan_scope_label(&gone, &projects), "user");
        assert_eq!(
            orphan_adopt_disabled_reason(&gone).as_deref(),
            Some("missing on disk")
        );
        let mut taken = row.clone();
        taken.conflict = Some("a hook named guard.sh exists".into());
        assert_eq!(
            orphan_adopt_disabled_reason(&taken).as_deref(),
            Some("a hook named guard.sh exists")
        );
    }
}
