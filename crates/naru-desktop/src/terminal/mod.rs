//! The Terminal: the global screen (`terminal`) and a project's tab
//! (`projects/<id>/terminal`, rooted at the project's folder). Task 2918 wires
//! the routes and a placeholder; the screen itself is a phase-9 child task.
//! See `docs/desktop.md`, "Terminal (phase 9)".

use crate::panels::tagged;
use crate::{Main, route};
use gpui::{AnyElement, App, IntoElement, ParentElement, WeakEntity};

/// The global route, and the route suffix of the project tab.
pub const ROUTE: &str = "terminal";

/// Which terminal a route opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    Global,
    Project(i64),
}

/// What the screen holds: the terminal it is pointed at.
#[derive(Default)]
pub struct Terminal {
    pub scope: Option<Scope>,
}

impl Main {
    /// The terminal the open route shows, if it is one.
    pub(crate) fn terminal_scope(&self) -> Option<Scope> {
        let screen = self.screen();
        if screen == ROUTE {
            return Some(Scope::Global);
        }
        (route::project_tab(&screen) == Some(ROUTE))
            .then(|| route::project_id(&screen).map(Scope::Project))
            .flatten()
    }

    /// Points the screen at the open terminal; nothing off it.
    pub(crate) fn sync_terminal(&mut self) {
        if let Some(scope) = self.terminal_scope() {
            self.terminal.scope = Some(scope);
        }
    }
}

/// The Terminal screen when its route is open.
pub fn render(_main: &WeakEntity<Main>, state: &Main, _cx: &App) -> Option<AnyElement> {
    state.terminal_scope()?;
    Some(
        tagged("terminal-screen".to_string(), "Terminal")
            .child("Terminal")
            .into_any_element(),
    )
}
