//! Shared by the headless tests (task 2977). The app's default layout is the
//! web's tiled `talk` preset, where the routed screen is a small pane beside
//! a whiteboard, a chat and a tab group: too cramped for the per-screen tests,
//! which click on a full-size screen. [`open_main`] opens a layout file that
//! holds no dock with the one-screen dock (the nav and Main, as before the
//! panes), and leaves any layout that has a dock alone. The pane tests
//! (`tests/panes.rs`) call `naru_desktop::open_main` directly.

#![allow(dead_code)]

use gpui::{App, Entity, WindowHandle};
use gpui_component::Root;
use naru_desktop::data::{Changes, Data};
use naru_desktop::layout::Layout;
use naru_desktop::{DOCK_KEY, DOCK_VERSION, Main};
use serde_json::{Value, json};
use std::path::PathBuf;

/// A tab group holding the named panels, the first active.
pub fn tabs(names: &[&str]) -> Value {
    let children: Vec<Value> = names
        .iter()
        .map(|n| json!({ "panel_name": n, "children": [], "info": { "panel": null } }))
        .collect();
    json!({ "panel_name": "TabPanel", "children": children, "info": { "tabs": { "active_index": 0 } } })
}

/// The dock state with the nav on the left (240 pt) and Main alone in the
/// center.
pub fn one_screen_dock() -> Value {
    json!({
        "version": DOCK_VERSION,
        "center": {
            "panel_name": "StackPanel",
            "children": [tabs(&["ScreenPanel"])],
            "info": { "stack": { "sizes": [760.0], "axis": 0 } }
        },
        "left_dock": {
            "panel": {
                "panel_name": "StackPanel",
                "children": [tabs(&["NavPanel"])],
                "info": { "stack": { "sizes": [240.0], "axis": 0 } }
            },
            "placement": "left",
            "size": 240.0,
            "open": true
        }
    })
}

/// `naru_desktop::open_main`, on the one-screen dock unless the layout file
/// already has a dock.
pub fn open_main(
    cx: &mut App,
    data: (Data, Changes),
    layout_path: PathBuf,
) -> gpui::Result<(WindowHandle<Root>, Entity<Main>)> {
    let mut layout = Layout::load(&layout_path);
    if !layout.panels.contains_key(DOCK_KEY) {
        layout
            .panels
            .insert(DOCK_KEY.to_string(), one_screen_dock());
        layout.save(&layout_path).expect("seed the layout");
    }
    naru_desktop::open_main(cx, data, layout_path)
}
