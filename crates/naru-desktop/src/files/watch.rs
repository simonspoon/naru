//! The Files tab follows the disk (task 2925), like the web's
//! `filesWatch.ts` over `GET /api/projects/<id>/files/watch`: the open
//! project's folder is watched through `core::files_watch` directly, and each
//! debounced change reads the tab again (the root, the expanded directories
//! and every open file). A new or removed entry appears in the tree; an open
//! file whose editor is clean takes the new text; one with unsaved edits
//! keeps them and asks, with the web's "changed on disk" bar
//! (`fileDirty.ts`'s `diskChange`).
//!
//! One watch at a time: the open Files tab's project. Leaving the tab, or
//! opening another project, drops it, and with it the core `Subscription`,
//! so the OS watcher stops (the hub lives only while a subscriber does).

use super::editor::normalize_newlines;
use crate::Main;
use gpui::{Context, Task, Window};
use naru::core::files_watch::WatchRegistry;
use std::sync::OnceLock;
use tokio::sync::broadcast::error::RecvError;

/// What a save says while the "changed on disk" bar is unanswered (the
/// web's `CHANGED_ON_DISK`).
pub const CHANGED_ON_DISK: &str =
    "This file changed on disk. Choose \"Reload\" or \"Keep mine\" first.";

/// The bar's two answers (the web's).
pub const RELOAD: &str = "Reload (discard my edits)";
pub const KEEP_MINE: &str = "Keep mine";

/// The bar's words for file `path`.
pub fn conflict_message(path: &str) -> String {
    let name = path.rsplit('/').next().unwrap_or(path);
    format!("{name} changed on disk.")
}

/// What a fresh read of a file means for its editor (`diskChange`). All
/// three texts are LF.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiskChange {
    /// The disk still holds what the draft started from.
    None,
    /// The disk moved and nothing here is worth keeping: the editor is
    /// clean, or already says what the disk does. Take the disk.
    Reload,
    /// The disk moved under unsaved work: ask, never resolve it silently.
    Conflict,
}

pub fn disk_change(baseline: &str, draft: &str, disk: &str) -> DiskChange {
    if disk == baseline {
        DiskChange::None
    } else if draft == baseline || draft == disk {
        DiskChange::Reload
    } else {
        DiskChange::Conflict
    }
}

/// The runtime core's watch hub debounces on (`core::files_watch` needs
/// tokio; GPUI does not run it). One worker thread for the whole app, made
/// on the first watch.
fn runtime() -> Option<&'static tokio::runtime::Runtime> {
    static RT: OnceLock<Option<tokio::runtime::Runtime>> = OnceLock::new();
    RT.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .thread_name("naru-files-watch")
            .enable_time()
            .build()
            .ok()
    })
    .as_ref()
}

/// The live watch: which project and folder, and the task holding its
/// subscription (dropping it ends the watch).
pub(super) struct Watch {
    project: i64,
    root: String,
    _task: Task<()>,
}

impl Main {
    /// Watches `root` for `project` (the open Files tab), unless that watch
    /// is already up; any other watch is dropped first. A watcher that
    /// cannot start leaves the tab as it was (the web's stream is then 503
    /// and the tree does not follow the disk either).
    pub(super) fn watch_files(
        &mut self,
        project: i64,
        root: String,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .files
            .watch
            .as_ref()
            .is_some_and(|w| w.project == project && w.root == root)
        {
            return;
        }
        self.files.watch = None;
        let Some(rt) = runtime() else { return };
        let registry = self
            .files
            .registry
            .get_or_insert_with(WatchRegistry::new)
            .clone();
        let sub = {
            let _in = rt.enter();
            registry.subscribe(&root)
        };
        let Ok(sub) = sub else { return };
        let task = cx.spawn_in(window, async move |this, cx| {
            // The whole subscription, not just its receiver (a closure takes
            // only the fields it uses): its hub handle is what keeps the
            // OS watch alive.
            let mut sub = sub;
            loop {
                match sub.rx.recv().await {
                    // A lag lost some bursts: reading everything again is
                    // what `dirs: null` asks for anyway.
                    Ok(_) | Err(RecvError::Lagged(_)) => {}
                    Err(RecvError::Closed) => break,
                }
                let alive = this.update_in(cx, |this, window, cx| {
                    this.files_disk_changed(project, window, cx)
                });
                if alive.is_err() {
                    break;
                }
            }
        });
        self.files.watch = Some(Watch {
            project,
            root,
            _task: task,
        });
    }

    /// What a change the watch heard does: `project`'s tab, still open,
    /// reads its folder and open files again (the web refetches only the
    /// levels named in `dirs`; reading every loaded one is the `dirs: null`
    /// case, and a tab holds few).
    pub fn files_disk_changed(&mut self, project: i64, window: &Window, cx: &mut Context<Self>) {
        if self.files_project() == Some(project) {
            self.load_files(window, cx);
        }
    }

    /// The project whose folder is being watched now, if any.
    pub fn files_watching(&self) -> Option<i64> {
        self.files.watch.as_ref().map(|w| w.project)
    }

    /// A read of open file `path` met its editor: reload a clean one, raise
    /// the bar over unsaved work. `saves` is the editor's save count when the
    /// read set out; a read from before a save (or during one) describes a
    /// disk that is gone and is not reconciled.
    pub(super) fn reconcile_disk(
        &mut self,
        project: i64,
        path: &str,
        content: &str,
        saves: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ed) = self.editor_at(project, path) else {
            return;
        };
        if ed.saving || ed.saves != saves {
            return;
        }
        let disk = normalize_newlines(content);
        let draft = ed.state.read(cx).value().to_string();
        match disk_change(&ed.baseline, &draft, &disk) {
            // The disk came back to what the draft started from: nothing
            // left to ask about (the web's bar is derived the same way).
            DiskChange::None => ed.disk = None,
            DiskChange::Reload => self.take_disk(project, path, disk, window, cx),
            DiskChange::Conflict => ed.disk = Some(disk),
        }
    }

    /// The editor of `path` shows `disk`, which is now its baseline: clean,
    /// the bar down, the caret kept where it was (clamped to the new text).
    pub(super) fn take_disk(
        &mut self,
        project: i64,
        path: &str,
        disk: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ed) = self.editor_at(project, path) else {
            return;
        };
        ed.disk = None;
        ed.dirty = false;
        ed.edits += 1;
        if ed.state.read(cx).value().as_ref() != disk {
            ed.state.update(cx, |s, cx| {
                let at = s.cursor_position();
                s.set_value(disk.clone(), window, cx);
                s.set_cursor_position(at, window, cx);
            });
        }
        ed.baseline = disk;
        self.refresh_find(project, cx);
        cx.notify();
    }

    /// The bar's answer for the focused pane's file: drop the edits and show
    /// the disk, or keep them (the disk's version becomes what the draft is
    /// measured against, and what the next save overwrites).
    pub fn answer_disk(
        &mut self,
        project: i64,
        reload: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = self.files.projects.get_mut(&project) else {
            return;
        };
        let Some(path) = p.active_path().map(String::from) else {
            return;
        };
        let Some(ed) = p.active_editor_mut() else {
            return;
        };
        let Some(disk) = ed.disk.take() else {
            return;
        };
        ed.error = None;
        if reload {
            self.take_disk(project, &path, disk, window, cx);
        } else {
            ed.dirty = ed.state.read(cx).value().as_ref() != disk;
            ed.baseline = disk;
            cx.notify();
        }
    }

    /// Whether the "changed on disk" bar is up over `project`'s open file.
    pub fn file_disk_conflict(&self, project: i64) -> bool {
        self.files
            .projects
            .get(&project)
            .and_then(|p| p.active_editor())
            .is_some_and(|ed| ed.disk.is_some())
    }
}
