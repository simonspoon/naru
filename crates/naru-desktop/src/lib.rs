//! Naru's native desktop app. Phase 1 (task 2891): one empty window.

use gpui::{
    App, AppContext, Bounds, Context, IntoElement, Render, Window, WindowBounds, WindowHandle,
    WindowOptions, div, px, size,
};
use gpui_component::Root;

pub const TITLE: &str = "Naru";

/// The main window's content: empty for now.
pub struct Main;

impl Render for Main {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// Opens the main window. `gpui_component::init` must have run on `cx`.
pub fn open_main(cx: &mut App) -> gpui::Result<WindowHandle<Root>> {
    let options = WindowOptions {
        titlebar: Some(gpui::TitlebarOptions {
            title: Some(TITLE.into()),
            ..Default::default()
        }),
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(1000.), px(680.)),
            cx,
        ))),
        ..Default::default()
    };
    cx.open_window(options, |window, cx| {
        let main = cx.new(|_| Main);
        cx.new(|cx| Root::new(main, window, cx))
    })
}
