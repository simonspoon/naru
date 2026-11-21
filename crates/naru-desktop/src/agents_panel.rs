//! The Agents dock pane (task 2982): the web's docked Agents panel
//! (`AgentListContent` + `renderCard` in `AgentSidebar.tsx`, the `.agent-card*`
//! rules of `App.css`) drawn from the watcher's session list. The rules are
//! `agent_cards.rs`; this only lays them out. Not drawn: opening a card as a
//! dock tab, the stop button, the recent-steps trail, the listening mic glyph on
//! the live card, the enter and leave animations, the alarm countdown.

use crate::Main;
use crate::agent_cards::{self as cards, BUCKETS, Bucket, Tint};
use crate::panels::tagged;
use crate::theme::{self, Palette, tokens};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Div, Hsla, InteractiveElement, IntoElement, ParentElement, Role,
    StatefulInteractiveElement, Styled, WeakEntity, div, px, rgb,
};
use naru::core::{AgentChild, AgentSession, Project};

/// `Date.now()`.
fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// One line that gives way with an ellipsis (`white-space: nowrap`).
fn one_line(el: Div) -> Div {
    el.min_w(px(0.))
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
}

/// The dot's colour (`.agent-card-dot-*`): amber working/busy/stale, green
/// active/done, red blocked/failed, violet for the live card, else muted.
fn dot_colour(p: &Palette, a: &AgentSession, pinned: bool) -> Hsla {
    if pinned {
        return p.violet;
    }
    let key = match cards::agent_tint(a) {
        Some(Tint::Active) => "active".to_string(),
        Some(Tint::Stale) => "stale".to_string(),
        None => a
            .state
            .clone()
            .or_else(|| a.status.clone())
            .unwrap_or_default(),
    };
    match key.as_str() {
        "working" | "busy" | "stale" => p.amber,
        "active" | "done" => p.green,
        "blocked" | "failed" => p.red,
        _ => p.muted,
    }
}

fn dot(colour: Hsla) -> Div {
    div()
        .flex_none()
        .size(px(8.))
        .mr(px(8.))
        .rounded_full()
        .bg(colour)
}

/// `.agent-chip`: a pill, never shrinking, capped at 10ch.
fn chip(text: String, colour: Hsla, p: &Palette) -> Div {
    one_line(div())
        .flex_none()
        .max_w(px(80.))
        .ml(px(6.4))
        .px(px(6.4))
        .rounded_full()
        .bg(p.surface_raised)
        .text_size(px(10.9))
        .text_color(colour)
        .child(text)
}

/// `.agent-child-tag`: the small violet word beside a name.
fn tag(text: &'static str, p: &Palette) -> Div {
    div()
        .flex_none()
        .ml(px(6.4))
        .text_size(px(9.6))
        .text_color(p.violet)
        .child(text)
}

/// `.agent-card-right`: the clock and the context, small and quiet.
fn right(parts: Vec<String>, p: &Palette) -> Div {
    div()
        .flex()
        .flex_none()
        .gap(px(7.))
        .ml_auto()
        .pl(px(8.))
        .items_center()
        .font_family(tokens::FONT_MONO)
        .text_size(px(10.9))
        .text_color(p.muted)
        .children(parts)
}

/// The card's frame: panel fill, 1px border, and the 3px accent edge (`--k`).
fn frame(id: String, label: String, accent: Hsla, fill: Hsla, p: &Palette) -> gpui::Stateful<Div> {
    tagged(id, label)
        .role(Role::Group)
        .relative()
        .w_full()
        .flex()
        .flex_col()
        .px(px(10.4))
        .py(px(8.))
        .rounded(tokens::RADIUS_SM)
        .bg(fill)
        .border_1()
        .border_color(p.border)
        .text_color(p.text)
        .child(
            div()
                .absolute()
                .left_0()
                .top_0()
                .bottom_0()
                .w(px(3.))
                .bg(accent),
        )
}

fn card(
    a: &AgentSession,
    pinned: bool,
    projects: &[Project],
    now: i64,
    p: &Palette,
) -> Vec<AnyElement> {
    let proj = cards::project_for_cwd(&a.cwd, projects);
    let label = cards::agent_label(a);
    let chips = cards::agent_chips(a, proj);
    let context = cards::format_context_tokens(a.context_tokens);
    let headline = cards::agent_headline(a);
    let step = cards::headline_since(a).map(|at| cards::elapsed_since(at, now));
    let wait = if pinned {
        cards::live_card_wait(a)
    } else {
        a.waiting_for.as_deref().filter(|w| !w.is_empty())
    };
    let note = cards::row_note(a);
    let stalled = cards::is_stalled_row(a);
    let model = cards::model_tag(a.model.as_deref());
    let visible = cards::visible_children(a, now);
    let subs = cards::card_children(if pinned {
        cards::without_listen(visible)
    } else {
        visible
    });
    let accent = if pinned {
        p.violet
    } else {
        rgb(cards::agent_color(&a.session_id)).into()
    };
    let finished = !pinned && a.state.as_deref() == Some("done");
    let accent_now = if finished { p.green } else { accent };
    let fill = if pinned { p.violet_dim } else { p.panel };
    let id = if pinned {
        "agents-live-card".to_string()
    } else {
        format!("agents-card-{}", a.session_id)
    };

    let mut clock = vec![cards::elapsed_since(a.started_at, now)];
    clock.extend(context);
    let title = div()
        .flex()
        .items_center()
        .child(dot(dot_colour(p, a, pinned)))
        .child(
            one_line(div())
                .flex_initial()
                .text_size(px(12.8))
                .font_weight(tokens::WEIGHT_HEADING)
                .text_color(accent)
                .child(label.clone()),
        )
        .when(cards::agent_kind_of(a) == cards::AgentKind::Runner, |d| {
            d.child(tag("run", p))
        })
        .when_some(chips.project, |d, text| d.child(chip(text, p.muted, p)))
        .when_some(chips.task, |d, text| d.child(chip(text, p.cyan, p)))
        .child(right(clock, p));

    let doing = headline.map(|text| {
        div()
            .mt(px(3.2))
            .flex()
            .items_baseline()
            .gap(px(5.6))
            .min_w(px(0.))
            .child(
                one_line(div())
                    .flex_initial()
                    .text_size(px(12.5))
                    .child(text),
            )
            .when_some(step, |d, age| {
                d.child(
                    div()
                        .flex_none()
                        .text_size(px(10.9))
                        .text_color(p.muted)
                        .child(format!("· {age}")),
                )
            })
    });

    let meta = (wait.is_some() || note.is_some() || stalled).then(|| {
        let badge = |text: String| {
            div()
                .px(px(8.))
                .rounded(tokens::RADIUS_SM)
                .border_1()
                .border_color(p.magenta.opacity(0.6))
                .bg(p.surface_raised)
                .text_size(px(12.8))
                .text_color(p.magenta)
                .child(text)
        };
        div()
            .mt(px(3.2))
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.))
            .text_size(px(12.8))
            .text_color(p.muted)
            .when_some(note, |d, n| d.child(n))
            .when_some(wait, |d, w| d.child(badge(w.to_string())))
            .when(stalled, |d| d.child(badge("stalled".to_string())))
    });

    let model_line = model.map(|m| {
        div()
            .mt(px(3.2))
            .w_full()
            .flex()
            .justify_end()
            .font_family(tokens::FONT_MONO)
            .text_size(px(10.4))
            .text_color(p.muted)
            .child(m)
    });

    let main_card = frame(id, label, accent_now, fill, p)
        .child(title)
        .children(doing)
        .children(meta)
        .children(model_line)
        .into_any_element();

    let mut out = vec![main_card];
    for (i, c) in subs.into_iter().enumerate() {
        out.push(sub_card(a, i, c, accent_now, now, p));
    }
    out
}

/// A sub-agent or shell under its parent (`.agent-subcard`).
fn sub_card(
    a: &AgentSession,
    index: usize,
    c: &AgentChild,
    accent: Hsla,
    now: i64,
    p: &Palette,
) -> AnyElement {
    let (name, body) = cards::child_card(c);
    let elapsed = cards::child_elapsed(c.started_at.as_deref(), now);
    let context = cards::format_context_tokens(c.context_tokens);
    let mut clock: Vec<String> = elapsed.into_iter().collect();
    clock.extend(context);
    let shell = c.kind == naru::core::AgentChildKind::Shell;
    let body = body.map(|text| {
        // A shell with no description shows its command as one.
        if shell && c.description.is_none() {
            format!("$ {text}")
        } else {
            text
        }
    });
    let fill = if shell { p.panel } else { p.surface_raised };
    // Indented by the wrapper's padding: a margin beside `w_full` would push
    // the card's right edge (and its clock) past the panel.
    let card = frame(
        format!("agents-subcard-{}-{index}", a.session_id),
        name.clone(),
        accent,
        fill,
        p,
    )
    .py(px(4.8))
    .child(
        div()
            .flex()
            .items_center()
            // Running (`active`) and finished (`done`) are both green.
            .child(dot(p.green))
            .child(
                one_line(div())
                    .flex_initial()
                    .text_size(px(12.8))
                    .font_weight(tokens::WEIGHT_HEADING)
                    .text_color(accent)
                    .child(name),
            )
            .when(!shell, |d| d.child(tag("sub-agent", p)))
            .child(right(clock, p)),
    )
    .children(body.map(|text| one_line(div()).mt(px(3.2)).text_size(px(12.5)).child(text)));
    div().w_full().pl(px(22.4)).child(card).into_any_element()
}

/// The collapsible bucket head (`.agent-sidebar-section-head`).
fn section_head(
    main: &WeakEntity<Main>,
    bucket: Bucket,
    count: usize,
    collapsed: bool,
    p: &Palette,
) -> AnyElement {
    let toggle = main.clone();
    tagged(
        format!("agents-section-{}", bucket.key()),
        format!("{} {count}", bucket.label()),
    )
    .w_full()
    .flex()
    .items_center()
    .gap(px(8.))
    .py(px(4.))
    .cursor_pointer()
    .text_size(px(12.8))
    .font_weight(tokens::WEIGHT_HEADING)
    .text_color(p.muted)
    .hover(|s| s.text_color(p.text_h))
    .on_click(move |_, _, cx| {
        toggle
            .update(cx, |m, cx| {
                m.watcher.toggle_agents_section(bucket);
                cx.notify();
            })
            .ok();
    })
    .child(
        div()
            .w(px(11.))
            .text_size(px(11.2))
            .child(if collapsed { "▸" } else { "▾" }),
    )
    .child(bucket.label())
    .child(
        div()
            .px(px(6.4))
            .rounded_full()
            .bg(p.surface_raised)
            .text_size(px(10.9))
            .child(count.to_string()),
    )
    .into_any_element()
}

/// The pane's body: the live card pinned on top, then the bucketed cards.
pub fn view(main: &WeakEntity<Main>, state: &Main, cx: &App) -> AnyElement {
    let p = theme::palette(cx).clone();
    let now = now_ms();
    let projects = state.project_list();
    let list = |cards: Vec<AnyElement>| div().flex().flex_col().gap(px(6.)).children(cards);
    let mut body: Vec<AnyElement> = Vec::new();
    match state.watcher.sessions() {
        None => {
            let (text, colour) = match state.watcher.error() {
                Some(e) => (e.to_string(), p.red),
                None => ("Loading…".to_string(), p.muted),
            };
            body.push(div().text_color(colour).child(text).into_any_element());
        }
        Some(sessions) => {
            let agent_id = state.live_agent_id();
            let (live_row, rest) =
                cards::pin_live_agent(&cards::newest_first(sessions), agent_id.as_deref());
            if let Some(a) = live_row {
                body.push(list(card(a, true, projects, now, &p)).into_any_element());
            }
            if rest.is_empty() && live_row.is_none() {
                body.push(
                    div()
                        .text_color(p.muted)
                        .child("No agents running.")
                        .into_any_element(),
                );
            }
            for bucket in BUCKETS {
                let in_bucket: Vec<&AgentSession> = rest
                    .iter()
                    .copied()
                    .filter(|a| cards::bucket_of(a) == bucket)
                    .collect();
                if in_bucket.is_empty() {
                    continue;
                }
                let collapsed = state.watcher.agents_section_collapsed(bucket);
                let mut section = div().flex().flex_col().child(section_head(
                    main,
                    bucket,
                    in_bucket.len(),
                    collapsed,
                    &p,
                ));
                if !collapsed {
                    section = section.child(list(
                        in_bucket
                            .into_iter()
                            .flat_map(|a| card(a, false, projects, now, &p))
                            .collect(),
                    ));
                }
                body.push(section.into_any_element());
            }
        }
    }
    div()
        .id("agents-list")
        .size_full()
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap(px(8.))
        .children(body)
        .into_any_element()
}
