//! The Library's bundle export and import (task 2964), the port of
//! `LibraryView.tsx`'s `export` / `import` buttons and `LibraryImportModal`.
//!
//! `export` is `core::library::export(store, None)` (the page is unscoped, so
//! it never sends `?project=`) written as pretty JSON to a file the person
//! picks in a save panel, `mesa-library-<date>.json` in `~/Downloads`
//! suggested (where the web page's download lands). `import` picks a file,
//! parses it (`libraryBundle.ts::parseBundle`), previews it with
//! `core::library::import_preview` and opens the import pane: each item's
//! status, its local-vs-imported diff, and for a conflict the keep local /
//! take imported pick (`libraryImport.ts`); `import` is
//! `core::library::import(store, bundle, "skip", resolutions)`.
//!
//! The pure parts are ports of `libraryBundle.ts` and `libraryImport.ts`,
//! unit tested below.

use crate::library::{act, diff_text, group, kind_label, lines_block};
use crate::prefs::{button, error_label, label, muted};
use crate::{Main, theme};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Context, IntoElement, ParentElement, PathPromptOptions,
    StatefulInteractiveElement as _, Styled, WeakEntity, Window, div,
};
use gpui_component::ActiveTheme;
use naru::core::library as core_library;
use naru::core::{LibraryBundle, LibraryImportResult, LibraryKind, LibraryScope};
use naru::core::{LibraryBundleItem, LibraryImportRow, LibraryImportStatus};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

// --- pure: libraryBundle.ts --------------------------------------------------

/// The one bundle format this build imports (`core::library::import`).
pub const BUNDLE_VERSION: u32 = 1;

/// The suggested filename, `mesa-library-<date>.json`, the date being the
/// bundle's own `exported_at` (`YYYY-MM-DD …`).
pub fn bundle_filename(exported_at: &str) -> String {
    let date = exported_at.get(..10).unwrap_or(exported_at);
    format!("mesa-library-{date}.json")
}

/// A bundle item's sibling files: a JSON object of strings, else `None` ("says
/// nothing about them").
fn bundle_files(value: Option<&Value>) -> Option<BTreeMap<String, String>> {
    value?
        .as_object()?
        .iter()
        .map(|(k, v)| Some((k.clone(), v.as_str()?.to_string())))
        .collect()
}

/// A bundle kind word: one of the seven, or the legacy `command` (a prompt
/// with `export_command` on).
fn kind_of(word: &str) -> Option<(LibraryKind, bool)> {
    if word == "command" {
        return Some((LibraryKind::Prompt, true));
    }
    crate::library::KINDS
        .iter()
        .find(|k| k.as_str() == word)
        .map(|&k| (k, false))
}

fn item_of(item: &Value, index: usize) -> Result<LibraryBundleItem, String> {
    let Some(it) = item.as_object() else {
        return Err(format!("Item {index} is not an object."));
    };
    let name = match it.get("name").and_then(Value::as_str) {
        Some(n) if !n.is_empty() => n.to_string(),
        _ => return Err(format!("Item {index} is missing a \"name\".")),
    };
    let Some((kind, legacy)) = it.get("kind").and_then(Value::as_str).and_then(kind_of) else {
        return Err(format!(
            "Item {index} (\"{name}\") has a missing or unrecognized \"kind\"."
        ));
    };
    let Some(scope) = it
        .get("scope")
        .and_then(Value::as_str)
        .and_then(LibraryScope::parse)
    else {
        return Err(format!(
            "Item {index} (\"{name}\") has a missing or unrecognized \"scope\"."
        ));
    };
    let Some(body) = it.get("body").and_then(Value::as_str) else {
        return Err(format!("Item {index} (\"{name}\") is missing a \"body\"."));
    };
    Ok(LibraryBundleItem {
        name,
        kind,
        scope,
        project: it.get("project").and_then(Value::as_str).map(String::from),
        body: body.to_string(),
        builtin_id: it
            .get("builtin_id")
            .and_then(Value::as_str)
            .map(String::from),
        export_command: legacy || it.get("export_command") == Some(&Value::Bool(true)),
        files: bundle_files(it.get("files")),
    })
}

/// Parses and checks a bundle file's text (`parseBundle`): total, every
/// failure a sentence the pane shows. The server re-validates on import.
pub fn parse_bundle(text: &str) -> Result<LibraryBundle, String> {
    let data: Value =
        serde_json::from_str(text).map_err(|_| "That file is not valid JSON.".to_string())?;
    let Some(obj) = data.as_object() else {
        return Err("A library bundle must be a JSON object.".to_string());
    };
    let Some(version) = obj.get("version").and_then(Value::as_f64) else {
        return Err("The bundle is missing a numeric \"version\" field.".to_string());
    };
    if version != f64::from(BUNDLE_VERSION) {
        return Err(format!(
            "Unknown bundle version {} — this Naru understands version {BUNDLE_VERSION}.",
            obj["version"]
        ));
    }
    let Some(items) = obj.get("items").and_then(Value::as_array) else {
        return Err("The bundle is missing an \"items\" array.".to_string());
    };
    let items = items
        .iter()
        .enumerate()
        .map(|(i, it)| item_of(it, i))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(LibraryBundle {
        version: BUNDLE_VERSION,
        exported_at: obj
            .get("exported_at")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        items,
    })
}

/// `n item(s) <word>`.
fn clause(n: usize, word: &str) -> String {
    format!("{n} item{} {word}", if n == 1 { "" } else { "s" })
}

/// The created/replaced/skipped/failed line after an import (`summarizeImport`).
pub fn summarize_import(results: &[LibraryImportResult]) -> String {
    let parts: Vec<String> = ["created", "replaced", "skipped", "failed"]
        .iter()
        .filter_map(|&s| {
            let n = results.iter().filter(|r| r.status == s).count();
            (n > 0).then(|| clause(n, s))
        })
        .collect();
    if parts.is_empty() {
        "Nothing to import.".to_string()
    } else {
        format!("{}.", parts.join(", "))
    }
}

// --- pure: libraryImport.ts --------------------------------------------------

/// A conflicting row's pick: keep the local body, or take the imported one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImportChoice {
    Skip,
    Replace,
}

impl ImportChoice {
    pub const ALL: [ImportChoice; 2] = [ImportChoice::Skip, ImportChoice::Replace];

    /// The wire word.
    pub fn as_str(self) -> &'static str {
        match self {
            ImportChoice::Skip => "skip",
            ImportChoice::Replace => "replace",
        }
    }

    /// What the person reads.
    pub fn label(self) -> &'static str {
        match self {
            ImportChoice::Skip => "keep local",
            ImportChoice::Replace => "take imported",
        }
    }
}

/// A row's key, unique even when a bundle carries one identity twice.
pub fn import_row_key(row: &LibraryImportRow, index: usize) -> String {
    format!(
        "{}-{}-{}-{}-{index}",
        row.kind.as_str(),
        row.scope.as_str(),
        row.project.as_deref().unwrap_or(""),
        row.name
    )
}

pub fn import_status_label(status: LibraryImportStatus) -> &'static str {
    match status {
        LibraryImportStatus::New => "New here",
        LibraryImportStatus::Identical => "Identical",
        LibraryImportStatus::Conflict => "Conflict",
        LibraryImportStatus::Unresolvable => "Unresolvable",
    }
}

pub fn import_status_explains(status: LibraryImportStatus) -> &'static str {
    match status {
        LibraryImportStatus::New => "Nothing here claims this item yet. Importing creates it.",
        LibraryImportStatus::Identical => {
            "A row here already holds this item, byte for byte. There is nothing to decide."
        }
        LibraryImportStatus::Conflict => {
            "A row here already holds this item with a different body. Keep the local one, \
             or take the imported one — nothing is merged."
        }
        LibraryImportStatus::Unresolvable => {
            "This item could not be matched against anything here, and importing it would \
             fail the same way. There is nothing to pick between."
        }
    }
}

/// Only a real conflict is picked.
pub fn is_pickable(row: &LibraryImportRow) -> bool {
    row.error.is_none() && row.status == LibraryImportStatus::Conflict
}

/// One resolution per pickable row, `skip` unless picked otherwise.
pub fn import_resolutions_for(
    rows: &[LibraryImportRow],
    choices: &HashMap<String, ImportChoice>,
) -> Vec<(core_library::LibraryImportKey, String)> {
    rows.iter()
        .enumerate()
        .filter(|(_, r)| is_pickable(r))
        .map(|(i, r)| {
            let choice = choices
                .get(&import_row_key(r, i))
                .copied()
                .unwrap_or(ImportChoice::Skip);
            (
                core_library::LibraryImportKey {
                    name: r.name.clone(),
                    kind: r.kind,
                    scope: r.scope,
                    project: r.project.clone(),
                },
                choice.as_str().to_string(),
            )
        })
        .collect()
}

/// The line above the rows (`summarizePreview`).
pub fn summarize_preview(rows: &[LibraryImportRow]) -> String {
    if rows.is_empty() {
        return "Nothing to import.".to_string();
    }
    let parts: Vec<String> = [
        (LibraryImportStatus::New, "new"),
        (LibraryImportStatus::Identical, "identical"),
        (LibraryImportStatus::Conflict, "conflicting"),
        (LibraryImportStatus::Unresolvable, "unresolvable"),
    ]
    .iter()
    .filter_map(|&(s, word)| {
        let n = rows.iter().filter(|r| r.status == s).count();
        (n > 0).then(|| clause(n, word))
    })
    .collect();
    format!("{}.", parts.join(", "))
}

// --- state -------------------------------------------------------------------

/// The import pane: a previewed bundle.
struct Preview {
    bundle: LibraryBundle,
    rows: Vec<LibraryImportRow>,
    choices: HashMap<String, ImportChoice>,
    importing: bool,
    results: Option<Vec<LibraryImportResult>>,
    error: Option<String>,
}

/// What the Library holds for export and import.
#[derive(Default)]
pub struct Bundle {
    /// A file is being read and previewed.
    reading: bool,
    /// The last failed export, read or preview (`library-bundle-error`).
    error: Option<String>,
    /// Where the last export went (`library-bundle-note`).
    note: Option<String>,
    preview: Option<Preview>,
}

impl Bundle {
    /// The open import pane's rows.
    pub fn preview_rows(&self) -> Option<&[LibraryImportRow]> {
        self.preview.as_ref().map(|p| p.rows.as_slice())
    }
}

/// Where the save panel opens: `~/Downloads`, else the home folder.
fn export_dir() -> PathBuf {
    let home = std::env::var_os("HOME").map_or_else(|| PathBuf::from("/"), PathBuf::from);
    let downloads = home.join("Downloads");
    if downloads.is_dir() { downloads } else { home }
}

impl Main {
    /// `export`: the bundle, then a save panel, then the file.
    fn export_library(&mut self, window: &Window, cx: &mut Context<Self>) {
        let b = &mut self.library.bundle;
        b.error = None;
        b.note = None;
        cx.notify();
        self.db_call(
            window,
            cx,
            |store| core_library::export(store, None),
            |this, bundle, window, cx| match bundle {
                Err(e) => {
                    this.library.bundle.error = Some(e);
                    cx.notify();
                }
                Ok(bundle) => this.save_bundle(bundle, window, cx),
            },
        );
    }

    fn save_bundle(&mut self, bundle: LibraryBundle, window: &Window, cx: &mut Context<Self>) {
        let picked =
            cx.prompt_for_new_path(&export_dir(), Some(&bundle_filename(&bundle.exported_at)));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(path))) = picked.await else {
                return;
            };
            let wrote = serde_json::to_string_pretty(&bundle)
                .map_err(|e| e.to_string())
                .and_then(|text| std::fs::write(&path, text).map_err(|e| e.to_string()));
            this.update(cx, |this, cx| {
                let b = &mut this.library.bundle;
                match wrote {
                    Ok(()) => {
                        b.note = Some(format!(
                            "Exported {} to {}.",
                            clause(bundle.items.len(), "").trim_end(),
                            path.display()
                        ))
                    }
                    Err(e) => b.error = Some(format!("Could not write {}: {e}", path.display())),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// `import`: an open panel, then [`Main::preview_bundle_file`].
    fn pick_bundle(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.library.bundle.reading {
            return;
        }
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picked.await
                && let Some(path) = paths.into_iter().next()
            {
                this.update_in(cx, |this, window, cx| {
                    this.preview_bundle_file(&path, window, cx)
                })
                .ok();
            }
        })
        .detach();
    }

    /// Reads and parses the file, then previews it against the db.
    fn preview_bundle_file(&mut self, path: &Path, window: &Window, cx: &mut Context<Self>) {
        let b = &mut self.library.bundle;
        b.error = None;
        b.note = None;
        let parsed = std::fs::read_to_string(path)
            .map_err(|e| format!("Could not read {}: {e}", path.display()))
            .and_then(|text| parse_bundle(&text));
        let bundle = match parsed {
            Ok(bundle) => bundle,
            Err(e) => {
                b.error = Some(e);
                cx.notify();
                return;
            }
        };
        b.reading = true;
        cx.notify();
        let sent = bundle.clone();
        self.db_call(
            window,
            cx,
            move |store| core_library::import_preview(store, &sent),
            move |this, rows, _, cx| {
                let b = &mut this.library.bundle;
                b.reading = false;
                match rows {
                    Ok(rows) => {
                        b.preview = Some(Preview {
                            bundle,
                            rows,
                            choices: HashMap::new(),
                            importing: false,
                            results: None,
                            error: None,
                        })
                    }
                    Err(e) => b.error = Some(e),
                }
                cx.notify();
            },
        );
    }

    fn close_import(&mut self, cx: &mut Context<Self>) {
        self.library.bundle.preview = None;
        cx.notify();
    }

    fn choose_import(&mut self, key: String, choice: ImportChoice, cx: &mut Context<Self>) {
        if let Some(p) = self.library.bundle.preview.as_mut() {
            p.choices.insert(key, choice);
            cx.notify();
        }
    }

    /// `keep all local` / `take all imported`.
    fn choose_all_import(&mut self, choice: ImportChoice, cx: &mut Context<Self>) {
        if let Some(p) = self.library.bundle.preview.as_mut() {
            p.choices = p
                .rows
                .iter()
                .enumerate()
                .filter(|(_, r)| is_pickable(r))
                .map(|(i, r)| (import_row_key(r, i), choice))
                .collect();
            cx.notify();
        }
    }

    /// The pane's `import`: every conflict's pick, `skip` for anything the
    /// preview did not see, then the list reloads.
    fn apply_import(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(p) = self.library.bundle.preview.as_mut() else {
            return;
        };
        if p.importing || p.results.is_some() {
            return;
        }
        let resolutions = import_resolutions_for(&p.rows, &p.choices);
        let bundle = p.bundle.clone();
        p.importing = true;
        p.error = None;
        cx.notify();
        self.db_call(
            window,
            cx,
            move |store| core_library::import(store, &bundle, "skip", &resolutions),
            |this, results, window, cx| {
                if let Some(p) = this.library.bundle.preview.as_mut() {
                    p.importing = false;
                    match results {
                        Ok(results) => p.results = Some(results),
                        Err(e) => p.error = Some(e),
                    }
                }
                this.load_library(window, cx);
                cx.notify();
            },
        );
    }
}

// --- rendering ---------------------------------------------------------------

/// The toolbar's `export` and `import` buttons.
pub(crate) fn buttons(main: &WeakEntity<Main>, state: &Main, cx: &App) -> [AnyElement; 2] {
    let reading = state.library.bundle.reading;
    [
        button(
            "library-bundle-export".to_string(),
            "export",
            false,
            true,
            cx,
        )
        .on_click(act(main, |m, window, cx| m.export_library(window, cx)))
        .into_any_element(),
        button(
            "library-bundle-import".to_string(),
            if reading { "reading…" } else { "import" },
            state.library.bundle.preview.is_some(),
            !reading,
            cx,
        )
        .on_click(act(main, |m, window, cx| m.pick_bundle(window, cx)))
        .into_any_element(),
    ]
}

/// The export/import messages and the import pane, under the toolbar.
pub(crate) fn panes(main: &WeakEntity<Main>, state: &Main, cx: &App) -> Vec<AnyElement> {
    let b = &state.library.bundle;
    let mut out = Vec::new();
    if let Some(e) = &b.error {
        out.push(error_label("library-bundle-error", e.clone(), cx).into_any_element());
    }
    if let Some(n) = &b.note {
        out.push(
            label("library-bundle-note", n.clone())
                .text_color(cx.theme().muted_foreground)
                .into_any_element(),
        );
    }
    if let Some(p) = &b.preview {
        out.push(import_pane(main, p, cx));
    }
    out
}

fn import_pane(main: &WeakEntity<Main>, p: &Preview, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let pal = theme::palette(cx).clone();
    let pickable = p.rows.iter().any(is_pickable);
    let rows = p.rows.iter().enumerate().map(|(n, row)| {
        let key = import_row_key(row, n);
        let id = format!("library-import-{n}");
        let chosen = p.choices.get(&key).copied().unwrap_or(ImportChoice::Skip);
        let status_color = match row.status {
            LibraryImportStatus::New => pal.green,
            LibraryImportStatus::Identical => pal.muted,
            LibraryImportStatus::Conflict => pal.amber,
            LibraryImportStatus::Unresolvable => pal.red,
        };
        let head = div()
            .flex()
            .items_center()
            .gap_2()
            .child(label(
                &format!("{id}-name"),
                format!("{} · {}", row.name, kind_label(row.kind)),
            ))
            .child(
                label(
                    &format!("{id}-status"),
                    import_status_label(row.status).to_string(),
                )
                .text_color(status_color),
            );
        let detail: AnyElement = if row.status == LibraryImportStatus::Unresolvable {
            error_label(
                &format!("{id}-error"),
                row.error.clone().unwrap_or_default(),
                cx,
            )
            .into_any_element()
        } else {
            let choices = is_pickable(row).then(|| {
                div()
                    .flex()
                    .gap_1()
                    .children(ImportChoice::ALL.iter().map(|&c| {
                        let k = key.clone();
                        button(
                            format!("{id}-{}", c.as_str()),
                            c.label(),
                            chosen == c,
                            p.results.is_none(),
                            cx,
                        )
                        .on_click(act(main, move |m, _, cx| m.choose_import(k.clone(), c, cx)))
                    }))
            });
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(muted(import_status_explains(row.status), cx))
                .children(choices)
                .children(
                    row.diff
                        .as_ref()
                        .filter(|d| !d.is_empty())
                        .map(|d| lines_block(&format!("{id}-diff"), diff_text(d, 100), cx)),
                )
                .into_any_element()
        };
        div()
            .flex()
            .flex_col()
            .gap_1()
            .p_1()
            .rounded(theme.radius)
            .border_1()
            .border_color(theme.border)
            .child(head)
            .child(detail)
    });
    let all = (pickable && p.results.is_none()).then(|| {
        div()
            .flex()
            .gap_1()
            .child(
                button(
                    "library-import-keep-all".to_string(),
                    "keep all local",
                    false,
                    true,
                    cx,
                )
                .on_click(act(main, |m, _, cx| {
                    m.choose_all_import(ImportChoice::Skip, cx)
                })),
            )
            .child(
                button(
                    "library-import-take-all".to_string(),
                    "take all imported",
                    false,
                    true,
                    cx,
                )
                .on_click(act(main, |m, _, cx| {
                    m.choose_all_import(ImportChoice::Replace, cx)
                })),
            )
    });
    let results = p.results.as_ref().map(|rs| {
        div()
            .flex()
            .flex_col()
            .child(label("library-import-summary", summarize_import(rs)))
            .children(rs.iter().enumerate().map(|(n, r)| {
                let text = match &r.error {
                    Some(e) => format!("{}: {} — {e}", r.name, r.status),
                    None => format!("{}: {}", r.name, r.status),
                };
                let l = label(&format!("library-import-result-{n}"), text);
                if r.error.is_some() {
                    l.text_color(theme.danger)
                } else {
                    l
                }
            }))
    });
    group("library-import-pane", "Import library")
        .flex()
        .flex_col()
        .gap_2()
        .p_2()
        .rounded(theme.radius)
        .border_1()
        .border_color(theme.border)
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(div().text_lg().child("Import library"))
                .child(
                    button("library-import-close".to_string(), "close", false, true, cx)
                        .on_click(act(main, |m, _, cx| m.close_import(cx))),
                ),
        )
        .child(label("library-import-preview", summarize_preview(&p.rows)))
        .children(all)
        .children(rows)
        .when(p.results.is_none(), |d| {
            d.child(
                div().child(
                    button(
                        "library-import-apply".to_string(),
                        if p.importing {
                            "importing…"
                        } else {
                            "import"
                        },
                        false,
                        !p.importing,
                        cx,
                    )
                    .on_click(act(main, |m, window, cx| m.apply_import(window, cx))),
                ),
            )
        })
        .when_some(p.error.clone(), |d, e| {
            d.child(error_label("library-import-error", e, cx))
        })
        .children(results)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bundle_parses_or_says_what_is_wrong_with_it() {
        assert_eq!(
            bundle_filename("2026-11-20 10:00:00"),
            "mesa-library-2026-11-20.json"
        );
        assert_eq!(
            parse_bundle("{").unwrap_err(),
            "That file is not valid JSON."
        );
        assert_eq!(
            parse_bundle("[]").unwrap_err(),
            "A library bundle must be a JSON object."
        );
        assert_eq!(
            parse_bundle(r#"{"items":[]}"#).unwrap_err(),
            "The bundle is missing a numeric \"version\" field."
        );
        assert_eq!(
            parse_bundle(r#"{"version":2,"items":[]}"#).unwrap_err(),
            "Unknown bundle version 2 — this Naru understands version 1."
        );
        assert_eq!(
            parse_bundle(r#"{"version":1}"#).unwrap_err(),
            "The bundle is missing an \"items\" array."
        );
        assert_eq!(
            parse_bundle(
                r#"{"version":1,"items":[{"name":"a","kind":"nope","scope":"user","body":""}]}"#
            )
            .unwrap_err(),
            "Item 0 (\"a\") has a missing or unrecognized \"kind\"."
        );
        assert_eq!(
            parse_bundle(r#"{"version":1,"items":[{"kind":"agent"}]}"#).unwrap_err(),
            "Item 0 is missing a \"name\"."
        );
        let b = parse_bundle(
            r#"{"version":1,"exported_at":"2026-11-20 10:00:00","items":[
                {"name":"a","kind":"command","scope":"user","body":"x","project":7},
                {"name":"s","kind":"skill","scope":"project","project":"p","body":"y",
                 "files":{"ref.md":"z"}, "export_command": "yes"},
                {"name":"t","kind":"skill","scope":"user","body":"y","files":{"bad":1}}]}"#,
        )
        .unwrap();
        assert_eq!(b.exported_at, "2026-11-20 10:00:00");
        // The legacy kind is a prompt that is also a slash command; a
        // wrongly-typed optional field reads as absent.
        assert_eq!(b.items[0].kind, LibraryKind::Prompt);
        assert!(b.items[0].export_command);
        assert_eq!(b.items[0].project, None);
        assert_eq!(b.items[1].project.as_deref(), Some("p"));
        assert!(!b.items[1].export_command);
        assert_eq!(
            b.items[1].files.as_ref().map(|f| f["ref.md"].as_str()),
            Some("z")
        );
        assert_eq!(b.items[2].files, None);
    }

    fn row(name: &str, status: LibraryImportStatus) -> LibraryImportRow {
        LibraryImportRow {
            name: name.into(),
            kind: LibraryKind::Agent,
            scope: LibraryScope::User,
            project: None,
            status,
            item_id: None,
            local_body: None,
            bundle_body: "b".into(),
            local_updated_at: None,
            diff: None,
            error: (status == LibraryImportStatus::Unresolvable).then(|| "no such project".into()),
        }
    }

    fn result(name: &str, status: &str) -> LibraryImportResult {
        LibraryImportResult {
            name: name.into(),
            kind: LibraryKind::Agent,
            scope: LibraryScope::User,
            status: status.into(),
            item_id: None,
            error: None,
        }
    }

    #[test]
    fn only_a_conflict_is_picked_and_an_untouched_one_keeps_local() {
        let rows = vec![
            row("a", LibraryImportStatus::New),
            row("b", LibraryImportStatus::Conflict),
            row("c", LibraryImportStatus::Conflict),
            row("d", LibraryImportStatus::Unresolvable),
            row("e", LibraryImportStatus::Identical),
        ];
        assert_eq!(
            summarize_preview(&rows),
            "1 item new, 1 item identical, 2 items conflicting, 1 item unresolvable."
        );
        assert_eq!(summarize_preview(&[]), "Nothing to import.");
        let mut choices = HashMap::new();
        choices.insert(import_row_key(&rows[2], 2), ImportChoice::Replace);
        let res: Vec<(String, String)> = import_resolutions_for(&rows, &choices)
            .into_iter()
            .map(|(k, c)| (k.name, c))
            .collect();
        assert_eq!(
            res,
            [
                ("b".to_string(), "skip".to_string()),
                ("c".to_string(), "replace".to_string())
            ]
        );
        assert_eq!(import_row_key(&rows[0], 0), "agent-user--a-0");
    }

    #[test]
    fn the_import_summary_omits_zero_counts() {
        assert_eq!(summarize_import(&[]), "Nothing to import.");
        assert_eq!(
            summarize_import(&[
                result("a", "created"),
                result("b", "created"),
                result("c", "skipped")
            ]),
            "2 items created, 1 item skipped."
        );
    }
}
