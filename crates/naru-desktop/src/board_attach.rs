//! The create-task form's staged attachments (task 2969; `CreateTaskPanel.tsx`
//! and `frontend/src/clipboardFiles.ts`): files picked or pasted before the
//! task exists, uploaded right after the create through
//! `Store::create_attachment` (what `POST /api/tasks/{id}/attachments` and
//! `naru attachment add` call).
//!
//! Pure logic lives here; the form's wiring is in `board.rs`.

use gpui::{ClipboardEntry, ClipboardItem};
use naru::core::Store;
use std::path::PathBuf;

/// Where a staged file's bytes come from. A picked file is read when the
/// upload runs (the web reads it then too), so a file that vanished meanwhile
/// is one failed upload, retried or removed like any other.
#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    Path(PathBuf),
    Bytes(Vec<u8>),
}

/// One file staged on the form: the chip's name and its bytes' source.
#[derive(Clone, Debug, PartialEq)]
pub struct Staged {
    pub name: String,
    pub source: Source,
}

/// The chips for files picked in the open panel: each named for its basename.
pub fn staged_from_paths(paths: Vec<PathBuf>) -> Vec<Staged> {
    paths
        .into_iter()
        .filter_map(|path| {
            let name = path.file_name()?.to_string_lossy().into_owned();
            Some(Staged {
                name,
                source: Source::Path(path),
            })
        })
        .collect()
}

/// `pasted-<now>[-<i>].<ext>`: the name a clipboard image is staged under.
/// The extension is what types it server-side (`guess_content_type` is
/// extension-only), so it is never left off.
pub fn pasted_name(now_ms: u128, index: usize, ext: &str) -> String {
    let suffix = if index == 0 {
        String::new()
    } else {
        format!("-{index}")
    };
    format!("pasted-{now_ms}{suffix}.{ext}")
}

/// Every image on the clipboard, staged under [`pasted_name`]; `[]` for a
/// paste carrying none, which the caller leaves to the focused field.
pub fn staged_from_clipboard(item: &ClipboardItem, now_ms: u128) -> Vec<Staged> {
    item.entries()
        .iter()
        .filter_map(|entry| match entry {
            ClipboardEntry::Image(image) => Some(image),
            _ => None,
        })
        .enumerate()
        .map(|(i, image)| Staged {
            name: pasted_name(now_ms, i, image.format.extension()),
            source: Source::Bytes(image.bytes.clone()),
        })
        .collect()
}

/// Uploads each staged file to task `task`; returns the failed ones as
/// `(index, message)`, leaving the rest uploaded.
pub fn upload(store: &mut Store, task: i64, staged: &[Staged]) -> Vec<(usize, String)> {
    let mut failed = Vec::new();
    for (i, file) in staged.iter().enumerate() {
        let bytes = match &file.source {
            Source::Bytes(bytes) => Ok(bytes.clone()),
            Source::Path(path) => {
                std::fs::read(path).map_err(|e| format!("failed to read {}: {e}", path.display()))
            }
        };
        let done = bytes.and_then(|bytes| {
            store
                .create_attachment(task, &file.name, &bytes, None)
                .map(|_| ())
                .map_err(|e| e.to_string())
        });
        if let Err(message) = done {
            failed.push((i, message));
        }
    }
    failed
}

/// The primary button's label (the web's): `create` before the task exists,
/// then `retry N attachment(s)` while some are staged, else `done`.
pub fn submit_label(created: bool, staged: usize) -> String {
    match (created, staged) {
        (false, _) => "create".to_string(),
        (true, 0) => "done".to_string(),
        (true, n) => format!("retry {n} attachment(s)"),
    }
}

/// The line shown when `failed` uploads did not land.
pub fn failure_line(failed: usize) -> String {
    format!("task created; {failed} attachment(s) failed to upload — remove or retry")
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Image, ImageFormat};

    #[test]
    fn pasted_images_are_named_with_a_typing_extension() {
        assert_eq!(pasted_name(5, 0, "png"), "pasted-5.png");
        assert_eq!(pasted_name(5, 2, "jpg"), "pasted-5-2.jpg");
    }

    #[test]
    fn only_clipboard_images_stage() {
        let text = ClipboardItem::new_string("hello".into());
        assert!(staged_from_clipboard(&text, 1).is_empty());
        let image = Image::from_bytes(ImageFormat::Png, vec![1, 2, 3]);
        let staged = staged_from_clipboard(&ClipboardItem::new_image(&image), 7);
        assert_eq!(
            staged,
            vec![Staged {
                name: "pasted-7.png".into(),
                source: Source::Bytes(vec![1, 2, 3]),
            }]
        );
    }

    #[test]
    fn the_submit_label_follows_the_web() {
        assert_eq!(submit_label(false, 3), "create");
        assert_eq!(submit_label(true, 0), "done");
        assert_eq!(submit_label(true, 2), "retry 2 attachment(s)");
    }
}
