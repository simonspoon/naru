//! The quit guard (task 2967): the web warns on page unload while a project
//! holds a dirty draft (`beforeunload`, `fileDrafts.ts`); the app does the
//! same for Cmd-Q and the close button. A quit with unsaved Files drafts is
//! refused, the app goes to the first such project's Files tab and raises its
//! guard (`panes::Action::Quit`: "discard and quit" / "keep editing"). The
//! guard asks about each dirty file in turn; a second quit while the guard is
//! up quits at once, dropping every draft.

use super::panes::Action;
use super::{ProjectFiles, TAB};
use crate::Main;
use gpui::{AnyWindowHandle, App, Context, KeyBinding, Window, actions};

actions!(naru_desktop_files, [QuitApp]);

/// What to ask about before quitting: the first dirty file (project id, path)
/// not already `discarded`, in project then path order; `None` lets the quit
/// go. `armed` (the quit guard is already up and the person quit again) lets
/// it go whatever is dirty.
pub fn quit_ask(
    dirty: &[(i64, String)],
    discarded: &[String],
    armed: bool,
) -> Option<(i64, String)> {
    if armed {
        return None;
    }
    let mut left: Vec<&(i64, String)> = dirty
        .iter()
        .filter(|(_, path)| !discarded.contains(path))
        .collect();
    left.sort();
    left.first()
        .map(|&(project, path)| (*project, path.clone()))
}

impl Main {
    /// Every project's dirty Files drafts, as (project id, path).
    pub fn dirty_files(&self) -> Vec<(i64, String)> {
        let mut out = Vec::new();
        for (&project, p) in &self.files.projects {
            out.extend(dirty_in(p).into_iter().map(|path| (project, path)));
        }
        out.sort();
        out
    }

    /// Whether a quit may go ahead now. With a dirty draft (not in
    /// `discarded`) it refuses: the project's Files tab opens with the guard
    /// naming the file. Nothing quits here; the caller does when this says
    /// `true`.
    pub fn quit_gate(
        &mut self,
        discarded: Vec<String>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let armed = self.files.projects.values().any(|p| {
            p.guard
                .as_ref()
                .is_some_and(|g| matches!(g.action, Action::Quit))
        });
        match quit_ask(&self.dirty_files(), &discarded, armed) {
            None => {
                self.files.quitting = true;
                true
            }
            Some((project, path)) => {
                self.raise_guard(project, path, Action::Quit, discarded, cx);
                self.open(crate::route::project_tab_route(project, TAB), window, cx);
                false
            }
        }
    }

    /// Whether the app is on its way out (a quit the guard let through).
    pub fn files_quitting(&self) -> bool {
        self.files.quitting
    }
}

fn dirty_in(p: &ProjectFiles) -> Vec<String> {
    p.docs
        .keys()
        .filter(|path| p.is_dirty(path))
        .cloned()
        .collect()
}

/// Wires Cmd-Q and the window's close button to the guard (`main.rs`): both
/// quit the app when [`Main::quit_gate`] allows it. The key's action runs
/// while the window is borrowed for the key event, so it asks on the next
/// turn (an update of the window from inside it fails).
pub fn install(window: AnyWindowHandle, main: &gpui::Entity<Main>, cx: &mut App) {
    let ask = {
        let main = main.clone();
        move |window: &Window, cx: &mut App| -> bool {
            main.update(cx, |m, cx| m.quit_gate(Vec::new(), window, cx))
        }
    };
    cx.bind_keys([KeyBinding::new("cmd-q", QuitApp, None)]);
    cx.on_action({
        let ask = ask.clone();
        move |_: &QuitApp, cx| {
            let ask = ask.clone();
            cx.defer(move |cx| {
                let allowed = window
                    .update(cx, |_, window, cx| ask(window, cx))
                    .unwrap_or(true);
                if allowed {
                    cx.quit();
                }
            });
        }
    });
    window
        .update(cx, |_, window, cx| {
            window.on_window_should_close(cx, move |window, cx| {
                let allowed = ask(window, cx);
                if allowed {
                    cx.quit();
                }
                allowed
            })
        })
        .ok();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(items: &[(i64, &str)]) -> Vec<(i64, String)> {
        items.iter().map(|&(p, s)| (p, s.to_string())).collect()
    }

    #[test]
    fn a_clean_app_quits() {
        assert_eq!(quit_ask(&[], &[], false), None);
    }

    #[test]
    fn a_dirty_file_is_asked_about_first_in_project_then_path_order() {
        let dirty = d(&[(2, "a.txt"), (1, "z.txt"), (1, "b.txt")]);
        assert_eq!(quit_ask(&dirty, &[], false), Some((1, "b.txt".into())));
    }

    #[test]
    fn a_discarded_draft_is_not_asked_again() {
        let dirty = d(&[(1, "a.txt"), (1, "b.txt")]);
        let gone = vec!["a.txt".to_string()];
        assert_eq!(quit_ask(&dirty, &gone, false), Some((1, "b.txt".into())));
        let all = vec!["a.txt".to_string(), "b.txt".to_string()];
        assert_eq!(quit_ask(&dirty, &all, false), None);
    }

    #[test]
    fn a_second_quit_with_the_guard_up_goes_through() {
        assert_eq!(quit_ask(&d(&[(1, "a.txt")]), &[], true), None);
    }
}
