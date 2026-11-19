//! Where the app keeps its window and panel layout between launches (task
//! 2892): `<naru home>/desktop/layout.json`. This is the state of one app on
//! one machine, so it is a file beside the config rather than a db table.
//!
//! The first launch ever has no file and opens the dashboard; afterwards the
//! app restores the last screen, and panels the person moved stay moved.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const FIRST_SCREEN: &str = "dashboard";

/// Where a window sits, in screen points: `x`/`y` are the window's top-left
/// corner (title bar included), `w`/`h` the size of its content (title bar
/// excluded), which is the pair GPUI takes when it opens a window.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Layout {
    /// The screen to open on, as a route (`dashboard`, `projects/2`, …).
    pub screen: String,
    /// The main window's bounds; `None` until it has been shown once.
    pub window: Option<Rect>,
    /// Per-panel state by panel id. Each screen owns the shape of its own
    /// entry, so a new panel needs no change here.
    pub panels: BTreeMap<String, serde_json::Value>,
}

impl Default for Layout {
    fn default() -> Self {
        Layout {
            screen: FIRST_SCREEN.to_string(),
            window: None,
            panels: BTreeMap::new(),
        }
    }
}

/// The layout file of this process's naru home (`NARU_HOME`, else `~/.naru`).
pub fn default_path() -> Option<PathBuf> {
    let home = std::env::home_dir()?;
    Some(
        naru::core::config::dot_dir_in(&home)
            .join("desktop")
            .join("layout.json"),
    )
}

impl Layout {
    /// The saved layout, or the first-launch one when the file is missing or
    /// does not parse: a damaged layout must never stop the app opening.
    pub fn load(path: &Path) -> Layout {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    /// Writes a sibling temp file and renames it over `path`, so a reader or
    /// a crash never sees half a file.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(self)?)?;
        std::fs::rename(&tmp, path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_or_damaged_file_is_the_first_launch_layout() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("desktop").join("layout.json");
        assert_eq!(Layout::load(&path), Layout::default());
        assert_eq!(Layout::default().screen, FIRST_SCREEN);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "{ not json").unwrap();
        assert_eq!(Layout::load(&path), Layout::default());
    }

    #[test]
    fn a_saved_layout_round_trips_and_old_files_gain_new_fields() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("desktop").join("layout.json");
        let mut layout = Layout {
            screen: "inbox".into(),
            window: Some(Rect {
                x: 10.,
                y: 20.,
                w: 800.,
                h: 600.,
            }),
            ..Layout::default()
        };
        layout.panels.insert(
            "task".into(),
            serde_json::json!({"side": "right", "width": 420}),
        );
        layout.save(&path).unwrap();
        assert_eq!(Layout::load(&path), layout);
        assert!(!path.with_extension("json.tmp").exists());
        // A file from a build that knew fewer fields still loads.
        std::fs::write(&path, r#"{"screen":"kb"}"#).unwrap();
        let old = Layout::load(&path);
        assert_eq!(old.screen, "kb");
        assert_eq!(old.window, None);
    }
}
