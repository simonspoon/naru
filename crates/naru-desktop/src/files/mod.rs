//! The project's Files tab (`projects/<id>/files`). Task 2918 wires the route
//! and a placeholder; the screen itself is a phase-9 child task. See
//! `docs/desktop.md`, "Files (phase 9)".

use crate::panels::tagged;
use crate::{Main, route};
use gpui::{AnyElement, App, IntoElement, ParentElement, WeakEntity};

/// The route suffix of this tab.
pub const TAB: &str = "files";

/// What the tab holds: the project it is pointed at.
#[derive(Default)]
pub struct Files {
    pub project: Option<i64>,
}

impl Main {
    /// The project whose Files tab is open, if one is.
    pub(crate) fn files_project(&self) -> Option<i64> {
        let screen = self.screen();
        (route::project_tab(&screen) == Some(TAB))
            .then(|| route::project_id(&screen))
            .flatten()
    }

    /// Points the tab at the open project; nothing off the tab.
    pub(crate) fn sync_files(&mut self) {
        if let Some(project) = self.files_project() {
            self.files.project = Some(project);
        }
    }
}

/// The Files screen when its route is open.
pub fn render(_main: &WeakEntity<Main>, state: &Main, _cx: &App) -> Option<AnyElement> {
    state.files_project()?;
    Some(
        tagged("files-screen".to_string(), "Files")
            .child("Files")
            .into_any_element(),
    )
}
