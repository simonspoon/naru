//! The pure parts of the Files tab: the tree's width rules
//! (`frontend/src/filesTreeWidth.ts`), the words for a file that is not shown
//! whole (`fileLimit.ts`, `FilesView.tsx`) and the flattening of the lazily
//! loaded tree levels into the rows the screen draws. No GPUI in here.

use naru::core::{FileContentView, FileTreeEntry};
use std::collections::{BTreeSet, HashMap};

/// What a first visit (nothing stored) gets.
pub const DEFAULT_TREE_WIDTH: f32 = 304.;

/// Narrower than this and tree rows clip to uselessness.
pub const MIN_TREE_WIDTH: f32 = 160.;

/// `clampFilesTreeWidth`: `width` into `[MIN_TREE_WIDTH, max]`; a `max` at or
/// below the floor leaves the floor (never a max below the min), and a
/// non-finite width is the default.
pub fn clamp_tree_width(width: f32, max: f32) -> f32 {
    if !width.is_finite() {
        return DEFAULT_TREE_WIDTH;
    }
    width.min(max.max(MIN_TREE_WIDTH)).max(MIN_TREE_WIDTH)
}

/// `loadFilesTreeWidth` over a stored JSON value: the default for nothing, a
/// non-number or one below the floor; any other number is kept as is (the
/// live ceiling is the window's, which the caller clamps against).
pub fn stored_tree_width(stored: Option<&serde_json::Value>) -> f32 {
    match stored.and_then(serde_json::Value::as_f64) {
        Some(w) if w.is_finite() && w >= f64::from(MIN_TREE_WIDTH) => w as f32,
        _ => DEFAULT_TREE_WIDTH,
    }
}

/// `limitLabel`: a byte limit as a person would call it (`8 MB`, `2.5 MB`,
/// `256 KB`), in binary units.
pub fn limit_label(bytes: u64) -> String {
    let mb = bytes as f64 / (1024. * 1024.);
    if mb >= 1. {
        let tenths = (mb * 10.).round() / 10.;
        if tenths.fract() == 0. {
            format!("{} MB", tenths as u64)
        } else {
            format!("{tenths} MB")
        }
    } else {
        format!("{} KB", (bytes as f64 / 1024.).round() as u64)
    }
}

/// `tooLargeNotice`: why a `truncated` file is read-only.
pub fn too_large_notice(edit_limit: u32) -> String {
    format!(
        "Too large to edit here ({} limit). This is the start of the file, read-only; Download saves all of it.",
        limit_label(u64::from(edit_limit))
    )
}

/// `NOT_UTF8_NOTICE`.
pub const NOT_UTF8_NOTICE: &str = "Not UTF-8, so it cannot be edited here. Characters that did not decode show as \u{FFFD}; Download saves the original bytes.";

/// The web's line for a binary file.
pub const BINARY_NOTICE: &str = "Binary file — cannot display.";

/// The web's line for a folder with nothing in it.
pub const EMPTY_FOLDER: &str = "This folder is empty.";

/// The web's line under a directory whose listing hit the per-directory cap.
pub const TRUNCATED_NOTE: &str = "This folder is larger than what's shown here.";

/// The web's line above the tree when the root's listing hit the cap.
pub const TRUNCATED_ROOT_NOTE: &str =
    "This folder is larger than what's shown here — the tree was capped.";

/// The web's line when nothing is open.
pub const SELECT_A_FILE: &str = "Select a file to see its content.";

/// What the file view says about `view` besides its text, or `None` for a
/// text file shown whole. Binary wins, then truncated, then not UTF-8.
pub fn notice(view: &FileContentView) -> Option<String> {
    if view.is_binary {
        Some(BINARY_NOTICE.to_string())
    } else if view.truncated {
        Some(too_large_notice(view.edit_limit))
    } else if view.not_utf8 {
        Some(NOT_UTF8_NOTICE.to_string())
    } else {
        None
    }
}

/// The text as the lines the view draws: split on `\n`, a `\r` before it
/// dropped, a tab as four spaces (the view is a fixed-height row per line),
/// and no empty line after a final newline.
pub fn display_lines(content: &str) -> Vec<String> {
    let mut lines: Vec<String> = content
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l).replace('\t', "    "))
        .collect();
    if content.ends_with('\n') || content.is_empty() {
        lines.pop();
    }
    lines
}

/// At most `max` characters of `text`: what an accessibility label carries of
/// a file that can be megabytes.
pub fn head(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}

/// One directory's listing as the tree holds it.
#[derive(Clone, Debug, PartialEq)]
pub enum Level {
    Loading,
    Failed,
    Loaded {
        entries: Vec<FileTreeEntry>,
        truncated: bool,
    },
}

/// One drawn row of the tree.
#[derive(Clone, Debug, PartialEq)]
pub enum Row {
    Entry {
        path: String,
        name: String,
        is_dir: bool,
        depth: usize,
        open: bool,
    },
    /// A line of muted text under a directory (`key` is unique per row).
    Note {
        key: String,
        depth: usize,
        text: &'static str,
    },
}

/// The visible rows, top to bottom: the root's entries in listing order, each
/// expanded directory followed by its own level (or a note while that level
/// loads, failed, is empty, or was capped).
pub fn rows(levels: &HashMap<String, Level>, expanded: &BTreeSet<String>) -> Vec<Row> {
    let mut out = Vec::new();
    let root_note = |text| Row::Note {
        key: String::new(),
        depth: 0,
        text,
    };
    match levels.get("") {
        None | Some(Level::Loading) => out.push(root_note("Loading…")),
        Some(Level::Failed) => out.push(root_note("Failed to load.")),
        Some(Level::Loaded { entries, .. }) => {
            if entries.is_empty() {
                out.push(root_note(EMPTY_FOLDER));
            }
            level(levels, expanded, "", 0, &mut out);
        }
    }
    out
}

fn level(
    levels: &HashMap<String, Level>,
    expanded: &BTreeSet<String>,
    dir: &str,
    depth: usize,
    out: &mut Vec<Row>,
) {
    let Some(Level::Loaded { entries, truncated }) = levels.get(dir) else {
        return;
    };
    for e in entries {
        let open = e.is_dir && expanded.contains(&e.path);
        out.push(Row::Entry {
            path: e.path.clone(),
            name: e.name.clone(),
            is_dir: e.is_dir,
            depth,
            open,
        });
        if !open {
            continue;
        }
        let note = |text| Row::Note {
            key: e.path.clone(),
            depth: depth + 1,
            text,
        };
        match levels.get(&e.path) {
            None | Some(Level::Loading) => out.push(note("Loading…")),
            Some(Level::Failed) => out.push(note("Failed to load.")),
            Some(Level::Loaded { entries, .. }) if entries.is_empty() => {
                out.push(note(EMPTY_FOLDER))
            }
            Some(Level::Loaded { .. }) => level(levels, expanded, &e.path, depth + 1, out),
        }
    }
    // The root's own cap is the line above the tree, not a row.
    if *truncated && !dir.is_empty() {
        out.push(Row::Note {
            key: format!("{dir}#truncated"),
            depth,
            text: TRUNCATED_NOTE,
        });
    }
}
