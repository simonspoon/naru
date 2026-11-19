//! Naru's native desktop app. Phase 2 (task 2892): the dev guard, the data
//! layer, the serve client and layout storage, behind a window that only
//! reports what the data layer loaded. The shell and screens come next.

pub mod data;
pub mod guard;
pub mod layout;
pub mod serve;

use data::{Changes, Data};
use futures::StreamExt;
use gpui::{
    App, AppContext, Bounds, Context, Entity, IntoElement, ParentElement, Render, Styled, Window,
    WindowBounds, WindowHandle, WindowOptions, div, point, px, size,
};
use gpui_component::Root;
use layout::Layout;
use naru::core::Project;
use std::path::PathBuf;

pub const TITLE: &str = "Naru";

/// A saved window narrower or shorter than this is not restored.
const MIN_WINDOW: f32 = 200.;

/// The main window's content.
pub struct Main {
    data: Data,
    /// `None` while the first load is in flight.
    projects: Option<Result<Vec<Project>, String>>,
    layout: Layout,
    layout_path: PathBuf,
}

impl Main {
    fn new(
        data: Data,
        mut changes: Changes,
        layout: Layout,
        layout_path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        // Another process committed: load again.
        cx.spawn(async move |this, cx| {
            while changes.next().await.is_some() {
                if this.update(cx, |this, cx| this.reload(cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        cx.observe_window_bounds(window, |this, window, _| {
            // A maximized or fullscreen window keeps the last windowed rect.
            let WindowBounds::Windowed(frame) = window.window_bounds() else {
                return;
            };
            let content = window.viewport_size();
            let rect = layout::Rect {
                x: frame.origin.x.into(),
                y: frame.origin.y.into(),
                w: content.width.into(),
                h: content.height.into(),
            };
            if this.layout.window != Some(rect) {
                this.layout.window = Some(rect);
                if let Err(e) = this.layout.save(&this.layout_path) {
                    eprintln!("naru-desktop: layout not saved: {e}");
                }
            }
        })
        .detach();
        let mut this = Main {
            data,
            projects: None,
            layout,
            layout_path,
        };
        this.reload(cx);
        this
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        // The list `naru project list` prints.
        let load = self.data.call(|store| store.list_projects());
        cx.spawn(async move |this, cx| {
            let loaded = load.await.map_err(|e| e.to_string());
            this.update(cx, |this, cx| {
                this.projects = Some(loaded);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// How many projects the data layer loaded; `None` while loading or
    /// after a failed load.
    pub fn project_count(&self) -> Option<usize> {
        self.projects.as_ref()?.as_ref().ok().map(Vec::len)
    }

    pub fn layout(&self) -> &Layout {
        &self.layout
    }

    fn status(&self) -> String {
        match &self.projects {
            None => "Loading…".to_string(),
            Some(Ok(projects)) => format!("{} projects", projects.len()),
            Some(Err(e)) => format!("Load failed: {e}"),
        }
    }
}

impl Render for Main {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().p_4().child(self.status())
    }
}

/// Opens the main window where the saved layout left it (centered the first
/// time). `gpui_component::init` must have run on `cx`.
pub fn open_main(
    cx: &mut App,
    (data, changes): (Data, Changes),
    layout_path: PathBuf,
) -> gpui::Result<(WindowHandle<Root>, Entity<Main>)> {
    let layout = Layout::load(&layout_path);
    // The saved rect, unless it is degenerate or on a display that is gone.
    let bounds = layout
        .window
        .map(|r| Bounds::new(point(px(r.x), px(r.y)), size(px(r.w), px(r.h))))
        .filter(|b| {
            b.size.width >= px(MIN_WINDOW)
                && b.size.height >= px(MIN_WINDOW)
                && cx.displays().iter().any(|d| d.bounds().intersects(b))
        })
        .unwrap_or_else(|| Bounds::centered(None, size(px(1000.), px(680.)), cx));
    let options = WindowOptions {
        titlebar: Some(gpui::TitlebarOptions {
            title: Some(TITLE.into()),
            ..Default::default()
        }),
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        ..Default::default()
    };
    let mut main = None;
    let window = cx.open_window(options, |window, cx| {
        let view = cx.new(|cx| Main::new(data, changes, layout, layout_path, window, cx));
        main = Some(view.clone());
        cx.new(|cx| Root::new(view, window, cx))
    })?;
    Ok((window, main.expect("the window built its view")))
}
