//! Agent-session attach (task 2968): the Terminal header's `terminal-attach`
//! opens `terminal-attach-list`, the background sessions `claude agents`
//! reports (every one on the global scope, those under the project's folder on
//! a project's), read off the UI thread. A row (`terminal-attach-<id>`) opens
//! a pane whose session is `claude attach <id>` (`pty::Launch::Attach`) in
//! place of the shell, as the web's `AgentSidebar` panes over
//! `/api/agents/:id/attach` do. See `docs/desktop.md`, "Terminal (phase 9)".

use super::panes::append_leaf;
use super::pty::Launch;
use super::{Entry, Scope};
use crate::Main;
use crate::panels::tagged;
use gpui::{
    AnyElement, App, Context, InteractiveElement, IntoElement, MouseButton, ParentElement, Role,
    StatefulInteractiveElement, Styled, WeakEntity, Window, px,
};
use gpui_component::ActiveTheme;
use naru::core::AgentSession;

/// What the open list shows.
pub(super) enum State {
    Loading,
    Ready(Vec<AgentSession>),
    Failed(String),
}

/// The list opened under one scope's header.
pub(super) struct AttachList {
    scope: Scope,
    state: State,
}

/// The sessions `claude attach` can take: a short `id` (kind `background`).
pub fn attachable(sessions: Vec<AgentSession>) -> Vec<AgentSession> {
    sessions
        .into_iter()
        .filter(|s| {
            s.kind == "background" && s.id.as_deref().is_some_and(super::pty::valid_agent_id)
        })
        .collect()
}

/// A row's words: `<id> <name or cwd>`.
pub fn row_label(s: &AgentSession) -> String {
    let what = s
        .name
        .as_deref()
        .filter(|n| !n.is_empty())
        .unwrap_or(&s.cwd);
    format!("{} {what}", s.id.as_deref().unwrap_or_default())
}

impl Main {
    /// Whether the attach list is open under `scope`'s header.
    pub(super) fn terminal_attach_open(&self, scope: Scope) -> bool {
        self.terminal
            .attach
            .as_ref()
            .is_some_and(|a| a.scope == scope)
    }

    /// `terminal-attach`: opens the list (and reads the sessions), or closes it.
    pub(super) fn terminal_attach_toggle(
        &mut self,
        scope: Scope,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if self.terminal_attach_open(scope) {
            self.terminal.attach = None;
            return cx.notify();
        }
        let dir: Option<String> = match (scope, self.terminal.sessions.get(&scope)) {
            (Scope::Project(_), Some(Entry::Live(p))) => Some(p.cwd.to_string_lossy().into_owned()),
            _ => None,
        };
        self.terminal.attach = Some(AttachList {
            scope,
            state: State::Loading,
        });
        // `claude agents` is a process: never on the UI thread.
        let read = cx.background_executor().spawn(async move {
            match dir {
                Some(dir) => naru::core::agents::list_under(&dir),
                None => naru::core::agents::list_all(),
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let read = read.await;
            this.update_in(cx, |this, _, cx| {
                if let Some(list) = this.terminal.attach.as_mut()
                    && list.scope == scope
                {
                    list.state = match read {
                        Ok(sessions) => State::Ready(attachable(sessions)),
                        Err(e) => State::Failed(e),
                    };
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// A row was chosen: closes the list and appends a pane attached to `id`,
    /// which takes the keyboard.
    pub(super) fn terminal_attach_pick(
        &mut self,
        scope: Scope,
        id: String,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.terminal.attach = None;
        self.grow_terminal(scope, Launch::Attach(id), window, cx, |t| {
            Some(append_leaf(t))
        });
        cx.notify();
    }
}

/// The open list under a scope's header, if there is one.
pub(super) fn list(
    main: &WeakEntity<Main>,
    state: &Main,
    scope: Scope,
    cx: &App,
) -> Option<AnyElement> {
    let open = state
        .terminal
        .attach
        .as_ref()
        .filter(|a| a.scope == scope)?;
    let theme = cx.theme();
    let (muted, hot) = (theme.muted_foreground, theme.list_active);
    let note = |id: &str, text: String, color: gpui::Hsla| {
        tagged(id.to_string(), text.clone())
            .role(Role::Label)
            .text_color(color)
            .child(text)
    };
    let body: Vec<AnyElement> = match &open.state {
        State::Loading => {
            vec![note("terminal-attach-loading", "loading agents".into(), muted).into_any_element()]
        }
        State::Failed(e) => {
            vec![note("terminal-attach-error", e.clone(), theme.danger).into_any_element()]
        }
        State::Ready(rows) if rows.is_empty() => {
            vec![
                note(
                    "terminal-attach-empty",
                    "no background agents".into(),
                    muted,
                )
                .into_any_element(),
            ]
        }
        State::Ready(rows) => rows
            .iter()
            .filter_map(|s| {
                let id = s.id.clone()?;
                let label = row_label(s);
                let pick = main.clone();
                let picked = id.clone();
                Some(
                    tagged(format!("terminal-attach-{id}"), label.clone())
                        .px_2()
                        .py_1()
                        .rounded(theme.radius)
                        .cursor_pointer()
                        .hover(move |s| s.bg(hot))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(move |_, window, cx| {
                            let id = picked.clone();
                            pick.update(cx, |m, cx| m.terminal_attach_pick(scope, id, window, cx))
                                .ok();
                        })
                        .child(label)
                        .into_any_element(),
                )
            })
            .collect(),
    };
    Some(
        tagged("terminal-attach-list".to_string(), "attachable agents")
            .role(Role::Group)
            .flex_none()
            .flex()
            .flex_col()
            .max_h(px(200.))
            .overflow_hidden()
            .p_1()
            .border_1()
            .border_color(theme.border)
            .rounded(theme.radius)
            .bg(theme.popover)
            .children(body)
            .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(id: Option<&str>, kind: &str, name: Option<&str>) -> AgentSession {
        serde_json::from_value(serde_json::json!({
            "pid": 1, "id": id, "cwd": "/tmp/work", "kind": kind,
            "startedAt": 0, "sessionId": "s", "name": name,
        }))
        .unwrap()
    }

    #[test]
    fn only_background_sessions_with_a_clean_id_attach() {
        let kept = attachable(vec![
            session(Some("job1"), "background", None),
            session(None, "background", None),
            session(Some("job2"), "interactive", None),
            session(Some("--evil"), "background", None),
            session(Some("a b"), "background", None),
        ]);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].id.as_deref(), Some("job1"));
    }

    #[test]
    fn a_row_is_the_id_and_the_name_else_the_folder() {
        assert_eq!(
            row_label(&session(Some("j1"), "background", Some("fix it"))),
            "j1 fix it"
        );
        assert_eq!(
            row_label(&session(Some("j1"), "background", None)),
            "j1 /tmp/work"
        );
    }
}
