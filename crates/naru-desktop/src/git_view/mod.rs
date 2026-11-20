//! The project's Git tab (`projects/<id>/git`). Task 2918 wires the route and
//! a placeholder; the screen itself is a phase-9 child task. See
//! `docs/desktop.md`, "Git (phase 9)".

use crate::panels::tagged;
use crate::{Main, route};
use gpui::{AnyElement, App, IntoElement, ParentElement, WeakEntity};

/// The route suffix of this tab.
pub const TAB: &str = "git";

/// What the tab holds: the project it is pointed at.
#[derive(Default)]
pub struct GitView {
    pub project: Option<i64>,
}

impl Main {
    /// The project whose Git tab is open, if one is.
    pub(crate) fn git_project(&self) -> Option<i64> {
        let screen = self.screen();
        (route::project_tab(&screen) == Some(TAB))
            .then(|| route::project_id(&screen))
            .flatten()
    }

    /// Points the tab at the open project; nothing off the tab.
    pub(crate) fn sync_git(&mut self) {
        if let Some(project) = self.git_project() {
            self.git.project = Some(project);
        }
    }
}

/// The Git screen when its route is open.
pub fn render(_main: &WeakEntity<Main>, state: &Main, _cx: &App) -> Option<AnyElement> {
    state.git_project()?;
    Some(
        tagged("git-screen".to_string(), "Git")
            .child("Git")
            .into_any_element(),
    )
}
