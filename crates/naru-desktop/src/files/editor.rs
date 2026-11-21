//! The Files tab's code editor (task 2920): an editable file (read whole,
//! UTF-8, not binary) opens in gpui-component's `EditorState` (its
//! code-editor kind) instead of the read-only list: highlighting by the
//! file's language tag, line numbers, a soft-wrap toggle, Cmd-S saving
//! through `core::files::write_file`, a dirty marker with a guard before a
//! dirty file's last tab closes, and a status bar (caret `line:col`,
//! line count, language) whose caret readout, or Ctrl-G, opens go to line.
//! See `docs/desktop.md`, "Files (phase 9)".
//!
//! The pure rules are ports of the web's modules, named where they sit:
//! `editorLanguage.ts`, `wordWrap.ts`, `fileDirty.ts`, `editorStatus.ts`
//! and `goToLine.ts`.

use super::{Root, WRAP_KEY};
use crate::Main;
use crate::panels::tagged;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, InteractiveElement, IntoElement,
    ParentElement, Role, StatefulInteractiveElement, Styled, Subscription, WeakEntity, Window,
    actions, div, px,
};
use gpui_component::ActiveTheme;
use gpui_component::input::{
    Editor, EditorState, Escape, Input, InputEvent, InputState, Position, RopeExt as _, Search,
};
use naru::core::FileContentView;
use naru::core::files::{read_file, write_file};

actions!(naru_files, [SaveFile, GoToLine]);

/// The key context around the editor, where Cmd-S and Ctrl-G bind.
pub const CONTEXT: &str = "FilesEditor";

/// The key context around the go-to-line prompt, where Escape closes it.
pub const GOTO_CONTEXT: &str = "FilesGoto";

/// The longest document (in characters) the editor still highlights
/// (`editorLanguage.ts`'s `HIGHLIGHT_MAX_CHARS`, task 2803): past it the file
/// is edited as plain text rather than not at all.
pub const HIGHLIGHT_MAX_CHARS: usize = 2 * 1024 * 1024;

/// The dirty marker's words (`fileDirty.ts`'s `tabLabel`).
pub const UNSAVED: &str = "unsaved changes";

/// What a failed save says when core gives no reason (the web's fallback).
pub const SAVE_FAILED: &str = "Failed to save file.";

/// The go-to-line prompt's placeholder (the web's).
pub const GOTO_PLACEHOLDER: &str = "line or line:column";

/// Whether a document of `chars` characters gets its grammar
/// (`highlightsAt`).
pub fn highlights_at(chars: usize) -> bool {
    chars <= HIGHLIGHT_MAX_CHARS
}

/// The gpui-component grammar a file's language tag edits with, or `None`
/// for plain text. The tags and their aliases are `editorLanguage.ts`'s
/// `EDITOR_LANGUAGE`; a grammar gpui-component does not ship (xml, scss,
/// less, objective-c, dart, perl, r, haskell, dockerfile, ini, powershell,
/// groovy) edits as plain text, as do the web's deliberately plain tags.
pub fn editor_language(token: Option<&str>) -> Option<&'static str> {
    let key = token?.to_lowercase();
    Some(match key.as_str() {
        "rust" | "rs" => "rust",
        // The server tags `.tsx` as `typescript` and `.jsx` as `javascript`;
        // the web loads the JSX-aware dialects for both, as here.
        "typescript" | "ts" | "tsx" => "tsx",
        "javascript" | "js" | "jsx" => "javascript",
        "python" | "py" => "python",
        "json" => "json",
        "markdown" | "md" => "markdown",
        "yaml" | "yml" => "yaml",
        "toml" => "toml",
        // A Makefile recipe is shell: the web's closest grammar too.
        "shell" | "sh" | "bash" | "zsh" | "console" | "makefile" | "make" => "bash",
        "html" | "markup" => "html",
        "css" => "css",
        "go" | "golang" => "go",
        "ruby" | "rb" => "ruby",
        "c" => "c",
        "cpp" => "cpp",
        "csharp" | "cs" | "c#" | "dotnet" => "csharp",
        "sql" => "sql",
        "swift" => "swift",
        "kotlin" | "kt" => "kotlin",
        "java" => "java",
        "php" => "php",
        "scala" => "scala",
        "lua" => "lua",
        "diff" | "patch" => "diff",
        "protobuf" | "proto" => "proto",
        _ => return None,
    })
}

/// Whether the editor soft-wraps, from the stored setting (`wordWrap.ts`):
/// only an exact `true` is on; nothing stored, or anything else, is off.
pub fn stored_wrap(stored: Option<&serde_json::Value>) -> bool {
    matches!(stored, Some(serde_json::Value::Bool(true)))
}

/// File content as the editor holds it: LF only (`normalizeNewlines`). The
/// draft and its baseline are then the same dialect, so a CRLF file opens
/// clean; saving it writes LF, as the web does.
pub fn normalize_newlines(content: &str) -> String {
    content.replace("\r\n", "\n").replace('\r', "\n")
}

/// Whether a file's view can be edited: read whole, UTF-8, not binary (what
/// `core::files::write_file` accepts back).
pub fn editable(view: &FileContentView) -> bool {
    !view.is_binary && !view.truncated && !view.not_utf8
}

/// `line` or `line:column` (a comma is accepted too), both 1-based, or
/// `None` for anything else; a missing column is 1 (`parseGoToLine`).
pub fn parse_go_to_line(input: &str) -> Option<(usize, usize)> {
    let s = input.trim();
    let (line, col) = match s.find([':', ',']) {
        Some(i) => (s[..i].trim_end(), Some(s[i + 1..].trim_start())),
        None => (s, None),
    };
    let number = |t: &str| {
        (!t.is_empty() && t.bytes().all(|b| b.is_ascii_digit()))
            .then(|| t.parse::<usize>().unwrap_or(usize::MAX))
    };
    Some((number(line)?, col.map_or(Some(1), number)?))
}

/// The 0-based (line, column in characters) the prompt's input names in
/// `text` (LF line breaks), or `None` when the input is not a position
/// (`goToOffset`). Clamped rather than refused: line 0 is line 1, a line past
/// the end is the last line, and a column past the end of its line is the
/// end of that line, never the start of the next.
pub fn go_to(text: &str, input: &str) -> Option<(usize, usize)> {
    let (line, col) = parse_go_to_line(input)?;
    let lines: Vec<&str> = text.split('\n').collect();
    let line = line.clamp(1, lines.len()) - 1;
    let len = lines[line].chars().count();
    Some((line, (col.max(1) - 1).min(len)))
}

/// The status bar's caret readout from a 0-based position: `line:col`,
/// 1-based.
pub fn caret_label(line: u32, col: u32) -> String {
    format!("{}:{}", line + 1, col + 1)
}

/// The status bar's length: `1 line`, `N lines`.
pub fn lines_label(lines: usize) -> String {
    if lines == 1 {
        "1 line".into()
    } else {
        format!("{lines} lines")
    }
}

/// The open file's path as the header labels it (`fileDirty.ts`'s
/// `tabLabel`).
pub fn path_label(path: &str, dirty: bool) -> String {
    if dirty {
        format!("{path} — {UNSAVED}")
    } else {
        path.to_string()
    }
}

/// The guard's words when another file would replace unsaved work.
pub fn guard_message(path: &str) -> String {
    let name = path.rsplit('/').next().unwrap_or(path);
    format!("{name} has unsaved changes.")
}

/// An editable file open in the editor.
pub(super) struct OpenEditor {
    pub(super) path: String,
    pub(super) state: Entity<EditorState>,
    /// The file on disk as this draft last knew it (LF): its content when
    /// opened, then what the last save wrote (or the disk "Keep mine" took).
    pub(super) baseline: String,
    pub(super) dirty: bool,
    /// The server's language tag, for the status bar.
    language: Option<String>,
    pub(super) saving: bool,
    pub(super) error: Option<String>,
    /// The disk's text when it moved under unsaved edits (task 2925): the
    /// "changed on disk" bar is up while this is set.
    pub(super) disk: Option<String>,
    /// How many saves have completed; a read from before the latest one is
    /// not reconciled.
    pub(super) saves: u64,
    /// Counts the edits seen, for the unfocused pane's cached mirror.
    pub(super) edits: u64,
    /// The go-to-line prompt, while open, and its subscription.
    goto: Option<(Entity<InputState>, Subscription)>,
    /// The find bar (`find.rs`), once opened.
    pub(super) find: Option<super::find::FindBar>,
    _subs: Vec<Subscription>,
}

/// One key binding per editor action, bound once with the app's others.
pub fn key_bindings() -> Vec<gpui::KeyBinding> {
    let mut keys = vec![
        gpui::KeyBinding::new("cmd-s", SaveFile, Some(CONTEXT)),
        gpui::KeyBinding::new("ctrl-g", GoToLine, Some(CONTEXT)),
    ];
    keys.extend(super::find::key_bindings());
    keys.extend(super::panes::key_bindings());
    keys.extend(super::quick_open::key_bindings());
    keys.extend(super::search::key_bindings());
    keys.extend(super::tree_ops::key_bindings());
    keys
}

impl Main {
    /// Opens `view` (file `path` of `project`) in a new editor.
    pub(super) fn open_editor(
        &mut self,
        project: i64,
        path: String,
        view: &FileContentView,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = normalize_newlines(&view.content);
        let language = editor_language(view.language.as_deref())
            .filter(|_| highlights_at(text.chars().count()));
        let wrap = stored_wrap(self.layout.panels.get(WRAP_KEY));
        let state = cx.new(|cx| {
            // Not `searchable`: Cmd-F bubbles to the Files find bar.
            let state = EditorState::new(window, cx)
                .line_number(true)
                .soft_wrap(wrap)
                .searchable(false);
            let mut state = match language {
                Some(l) => state.language(l),
                None => state,
            };
            state.set_value(text.clone(), window, cx);
            state
        });
        let watched = path.clone();
        let subs = vec![
            cx.subscribe_in(
                &state,
                window,
                move |this, state, e: &InputEvent, window, cx| {
                    if matches!(e, InputEvent::Change) {
                        let value = state.read(cx).value();
                        if let Some(ed) = this.editor_at(project, &watched)
                            && ed.state == *state
                        {
                            ed.dirty = value.as_ref() != ed.baseline;
                            ed.edits += 1;
                            // Typed (or undone) back to nothing worth keeping
                            // under an unanswered bar: take the disk, as a clean
                            // editor would have.
                            if let Some(disk) = ed.disk.clone()
                                && super::watch::disk_change(&ed.baseline, &value, &disk)
                                    == super::watch::DiskChange::Reload
                            {
                                this.take_disk(project, &watched, disk, window, cx);
                            }
                            this.refresh_find(project, cx);
                        }
                    }
                    cx.notify();
                },
            ),
            // The caret moves without a Change: the status bar follows it.
            cx.observe(&state, |_, _, cx| cx.notify()),
        ];
        if let Some(doc) = self
            .files
            .projects
            .get_mut(&project)
            .and_then(|p| p.docs.get_mut(&path))
        {
            doc.editor = Some(OpenEditor {
                path,
                state,
                baseline: text,
                dirty: false,
                language: view.language.clone(),
                saving: false,
                error: None,
                disk: None,
                saves: 0,
                edits: 0,
                goto: None,
                find: None,
                _subs: subs,
            });
        }
    }

    /// The focused pane's active file's editor.
    fn editor_mut(&mut self, project: i64) -> Option<&mut OpenEditor> {
        self.files.projects.get_mut(&project)?.active_editor_mut()
    }

    /// The editor of open file `path`, whichever pane shows it.
    pub(super) fn editor_at(&mut self, project: i64, path: &str) -> Option<&mut OpenEditor> {
        self.files
            .projects
            .get_mut(&project)?
            .docs
            .get_mut(path)?
            .editor
            .as_mut()
    }

    /// Writes the editor's text to disk through `core::files::write_file`,
    /// off the UI thread. What was sent becomes the baseline, so the file
    /// reads clean unless more was typed meanwhile; a refusal is said in the
    /// header and the draft stays. Refused while the "changed on disk" bar
    /// is up, and the disk is read first: a change the watch has not
    /// delivered yet raises the bar instead of being overwritten (a check,
    /// not a lock, like the web's).
    pub(super) fn save_file(&mut self, project: i64, cx: &mut Context<Self>) {
        let Some(p) = self.files.projects.get_mut(&project) else {
            return;
        };
        let Root::Live(root) = p.root.clone() else {
            return;
        };
        let Some(ed) = p.active_editor_mut() else {
            return;
        };
        if ed.saving {
            return;
        }
        if ed.disk.is_some() {
            ed.error = Some(super::watch::CHANGED_ON_DISK.to_string());
            cx.notify();
            return;
        }
        ed.saving = true;
        ed.error = None;
        let text = ed.state.read(cx).value().to_string();
        let (path, state) = (ed.path.clone(), ed.state.clone());
        let baseline = ed.baseline.clone();
        let write = cx.background_executor().spawn({
            let (root, path, text) = (root.clone(), path.clone(), text.clone());
            async move {
                if let Some(v) = read_file(&root, &path)
                    && editable(&v)
                {
                    let disk = normalize_newlines(&v.content);
                    if disk != baseline && disk != text {
                        return Err(disk);
                    }
                }
                Ok(write_file(&root, &path, &text))
            }
        });
        cx.spawn(async move |this, cx| {
            let wrote = write.await;
            this.update(cx, |this, cx| {
                let Some(ed) = this.editor_at(project, &path) else {
                    return;
                };
                if ed.state != state {
                    return;
                }
                ed.saving = false;
                let mut clean = false;
                match wrote {
                    // The disk moved since the draft last knew it.
                    Err(disk) => ed.disk = Some(disk),
                    Ok(Ok(())) => {
                        ed.dirty = ed.state.read(cx).value().as_ref() != text;
                        ed.baseline = text;
                        ed.saves += 1;
                        clean = !ed.dirty;
                    }
                    Ok(Err(e)) => {
                        ed.error = Some(match e {
                            naru::core::files::WriteFileError::Validation(why) => why.to_string(),
                            _ => SAVE_FAILED.to_string(),
                        })
                    }
                }
                // Nothing unsaved is left for the guard to protect.
                if clean
                    && let Some(p) = this.files.projects.get_mut(&project)
                    && p.guard.as_ref().is_some_and(|g| g.path == path)
                {
                    p.guard = None;
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// Opens the go-to-line prompt and focuses it.
    pub(super) fn open_goto(&mut self, project: i64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ed) = self.editor_mut(project) else {
            return;
        };
        if let Some((goto, _)) = &ed.goto {
            goto.update(cx, |s, cx| s.focus(window, cx));
            return;
        }
        let goto = cx.new(|cx| InputState::new(window, cx).placeholder(GOTO_PLACEHOLDER));
        goto.update(cx, |s, cx| s.focus(window, cx));
        let sub = cx.subscribe_in(
            &goto,
            window,
            move |this, goto, e: &InputEvent, window, cx| match e {
                InputEvent::PressEnter { .. } => {
                    let input = goto.read(cx).value().to_string();
                    this.go_to_line(project, &input, window, cx);
                }
                InputEvent::Blur => this.close_goto(project, false, window, cx),
                _ => {}
            },
        );
        ed.goto = Some((goto, sub));
        cx.notify();
    }

    /// Closes the prompt; `refocus` hands the caret back to the code.
    pub(super) fn close_goto(
        &mut self,
        project: i64,
        refocus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ed) = self.editor_mut(project) else {
            return;
        };
        if ed.goto.take().is_some() {
            if refocus {
                ed.state.update(cx, |s, cx| s.focus(window, cx));
            }
            cx.notify();
        }
    }

    /// Moves the caret where the prompt's `input` says (`go_to`) and closes
    /// the prompt; an input that is not a position leaves it open.
    fn go_to_line(
        &mut self,
        project: i64,
        input: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ed) = self.editor_mut(project) else {
            return;
        };
        let text = ed.state.read(cx).value();
        let Some((line, col)) = go_to(&text, input) else {
            return;
        };
        ed.goto = None;
        ed.state.update(cx, |s, cx| {
            s.set_cursor_position(Position::new(line as u32, col as u32), window, cx)
        });
        cx.notify();
    }

    /// Flips soft wrap for every open editor and keeps the setting.
    pub(super) fn toggle_wrap(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let wrap = !stored_wrap(self.layout.panels.get(WRAP_KEY));
        self.layout
            .panels
            .insert(WRAP_KEY.to_string(), serde_json::Value::Bool(wrap));
        self.save();
        for p in self.files.projects.values() {
            for ed in p.docs.values().filter_map(|d| d.editor.as_ref()) {
                ed.state
                    .update(cx, |s, cx| s.set_soft_wrap(wrap, window, cx));
            }
        }
        cx.notify();
    }

    /// The guard's answer: drop the draft and run the action that raised it
    /// again (it may ask about the next dirty file), or keep editing.
    pub(super) fn answer_guard(
        &mut self,
        project: i64,
        discard: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = self.files.projects.get_mut(&project) else {
            return;
        };
        let Some(mut guard) = p.guard.take() else {
            return;
        };
        if discard {
            guard.discarded.push((project, guard.path.clone()));
            self.run_action(project, guard.action, guard.discarded, window, cx);
        }
        cx.notify();
    }

    /// Whether `project`'s open file has unsaved edits.
    pub fn file_dirty(&self, project: i64) -> bool {
        self.files
            .projects
            .get(&project)
            .and_then(|p| p.active_editor())
            .is_some_and(|ed| ed.dirty)
    }

    /// The editor's text for `project`'s open file, if it is in the editor.
    pub fn editor_text(&self, project: i64, cx: &App) -> Option<String> {
        let ed = self.files.projects.get(&project)?.active_editor()?;
        Some(ed.state.read(cx).value().to_string())
    }

    /// The editor of `project`'s open file, if it is in one.
    pub fn file_editor(&self, project: i64) -> Option<Entity<EditorState>> {
        Some(
            self.files
                .projects
                .get(&project)?
                .active_editor()?
                .state
                .clone(),
        )
    }

    /// The status bar's caret readout for `project`'s open file.
    pub fn file_caret(&self, project: i64, cx: &App) -> Option<String> {
        let ed = self.files.projects.get(&project)?.active_editor()?;
        let at = ed.state.read(cx).cursor_position();
        Some(caret_label(at.line, at.character))
    }
}

/// The open file in the editor: header (path, dirty marker, Save, a save
/// error), the editor, the status bar.
pub(super) fn render(
    main: &WeakEntity<Main>,
    project: i64,
    ed: &OpenEditor,
    wrap: bool,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let (muted, danger) = (theme.muted_foreground, theme.danger);
    let pal = crate::theme::palette(cx);
    let state = ed.state.read(cx);
    let at = state.cursor_position();
    let lines = state.text().lines_len();
    let label: String = state.text().chars().take(super::LABEL_CHARS).collect();
    // `.files-edit-btn`: the shared button at .8rem (Save is disabled, muted,
    // while there is nothing to save).
    let button = |id: &str, text: String, enabled: bool| {
        crate::theme::button(tagged(id.to_string(), text.clone()), false, enabled, cx)
            .flex_none()
            .text_size(px(12.8))
            .cursor_pointer()
            .child(text)
    };
    let save = {
        let main = main.clone();
        button(
            "file-save",
            if ed.saving { "Saving…" } else { "Save" }.into(),
            ed.dirty && !ed.saving,
        )
        .on_click(move |_, _, cx| {
            main.update(cx, |m, cx| m.save_file(project, cx)).ok();
        })
    };
    // `.files-content-header`: sans .85rem on `--panel` over a hairline, the
    // path in the file's language accent.
    let accent = super::syntax::accent_colour(ed.language.as_deref(), pal);
    let head = div()
        .flex()
        .items_center()
        .gap_2()
        .flex_none()
        .px(px(12.))
        .py(px(8.))
        .bg(pal.panel)
        .border_b_1()
        .border_color(pal.hairline)
        .text_size(crate::theme::tokens::TEXT_SM)
        .child(
            tagged("file-view-path".to_string(), path_label(&ed.path, ed.dirty))
                .role(Role::Label)
                .min_w(px(0.))
                .truncate()
                .text_color(accent)
                .child(ed.path.clone()),
        )
        .when(ed.dirty, |d| {
            d.child(
                tagged("file-dirty".to_string(), UNSAVED)
                    .role(Role::Label)
                    .text_color(muted)
                    .child(format!("● {UNSAVED}")),
            )
        })
        .child(div().flex_1())
        .child(save);
    let (on_save, on_goto) = (main.clone(), main.clone());
    let (on_search, on_find, on_replace) = (main.clone(), main.clone(), main.clone());
    let find_bar = ed
        .find
        .as_ref()
        .and_then(|bar| super::find::render(main, project, bar, cx));
    let editor = tagged("file-view".to_string(), label)
        .role(Role::Group)
        .key_context(CONTEXT)
        .on_action(move |_: &SaveFile, _, cx| {
            on_save.update(cx, |m, cx| m.save_file(project, cx)).ok();
        })
        .on_action(move |_: &GoToLine, window, cx| {
            on_goto
                .update(cx, |m, cx| m.open_goto(project, window, cx))
                .ok();
        })
        // Cmd-F: the editor's (or the bar's own field's) `Search`, or
        // `FindInFile` with the focus elsewhere in here.
        .on_action(move |_: &Search, window, cx| {
            on_search
                .update(cx, |m, cx| m.open_find(project, false, window, cx))
                .ok();
        })
        .on_action(move |_: &super::find::FindInFile, window, cx| {
            on_find
                .update(cx, |m, cx| m.open_find(project, false, window, cx))
                .ok();
        })
        .on_action(move |_: &super::find::ReplaceInFile, window, cx| {
            on_replace
                .update(cx, |m, cx| m.open_find(project, true, window, cx))
                .ok();
        })
        .flex_1()
        .flex()
        .flex_col()
        .min_h(px(0.))
        // `.files-editor-stack`: no frame; mono .8rem.
        .font_family(theme.mono_font_family.clone())
        .text_size(px(12.8))
        .when_some(find_bar, |d, bar| d.child(div().p_1().child(bar)))
        .child(
            div()
                .flex_1()
                .min_h(px(0.))
                .child(Editor::new(&ed.state).h_full().bordered(false)),
        );
    let caret = caret_label(at.line, at.character);
    let caret_el = match &ed.goto {
        Some((goto, _)) => {
            let close = main.clone();
            tagged("file-goto".to_string(), "Go to line")
                .key_context(GOTO_CONTEXT)
                // Escape reaches here before the focused field swallows it.
                .capture_action(move |_: &Escape, window, cx| {
                    close
                        .update(cx, |m, cx| m.close_goto(project, true, window, cx))
                        .ok();
                })
                .w(px(160.))
                .child(Input::new(goto).aria_label("Go to line"))
                .into_any_element()
        }
        None => {
            let open = main.clone();
            // `.files-goto-btn`: reads as the text it replaced (`Ln 1, Col 1`)
            // until pointed at; its label stays the bare `line:col`.
            let (line, col) = caret.split_once(':').unwrap_or(("1", "1"));
            let words = format!("Ln {line}, Col {col}");
            let cyan = pal.cyan;
            tagged("file-status-caret".to_string(), caret.clone())
                .flex_none()
                .cursor_pointer()
                .hover(move |s| s.text_color(cyan))
                .child(words)
                .on_click(move |_, window, cx| {
                    open.update(cx, |m, cx| m.open_goto(project, window, cx))
                        .ok();
                })
                .into_any_element()
        }
    };
    let wrap_btn = {
        let main = main.clone();
        let text = format!("Wrap: {}", if wrap { "on" } else { "off" });
        button("file-wrap", text, true).on_click(move |_, window, cx| {
            main.update(cx, |m, cx| m.toggle_wrap(window, cx)).ok();
        })
    };
    let words = |id: &str, text: String| {
        tagged(id.to_string(), text.clone())
            .role(Role::Label)
            .text_color(muted)
            .child(text)
    };
    // `.files-status-bar`: mono .75rem `--muted` on `--panel` over a hairline.
    let status = tagged("file-status".to_string(), "Status")
        .role(Role::Group)
        .flex()
        .flex_none()
        .flex_wrap()
        .items_center()
        .gap(px(12.))
        .px(px(12.))
        .py(px(4.))
        .bg(pal.panel)
        .border_t_1()
        .border_color(pal.hairline)
        .font_family(crate::theme::tokens::FONT_MONO)
        .text_size(px(12.))
        .text_color(muted)
        .child(caret_el)
        .child(words("file-status-lines", lines_label(lines)))
        .child(words(
            "file-status-language",
            ed.language.clone().unwrap_or_else(|| "plain text".into()),
        ))
        .child(div().flex_1())
        .child(wrap_btn);
    div()
        .flex_1()
        .min_w(px(0.))
        .min_h(px(0.))
        .flex()
        .flex_col()
        .child(head)
        .when_some(ed.error.clone(), |d, e| {
            d.child(
                tagged("file-save-error".to_string(), e.clone())
                    .role(Role::Label)
                    .text_color(danger)
                    .child(e),
            )
        })
        .when(ed.disk.is_some(), |d| {
            d.child(render_disk_bar(main, project, &ed.path, cx))
        })
        .child(editor)
        .child(status)
        .into_any_element()
}

/// The guard over a dirty file whose last tab was asked to close (or, with
/// `quit`, the app to quit): discard the draft and go on, or keep editing.
pub(super) fn render_guard(
    main: &WeakEntity<Main>,
    project: i64,
    path: &str,
    quit: bool,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let (danger, border) = (theme.danger, theme.border);
    let button = |id: &str, text: &str| {
        tagged(id.to_string(), text.to_string())
            .flex_none()
            .px_2()
            .rounded(theme.radius)
            .border_1()
            .border_color(border)
            .cursor_pointer()
            .hover(|s| s.bg(theme.list_active))
            .child(text.to_string())
    };
    let discard_text = if quit {
        "discard and quit"
    } else {
        "discard and close"
    };
    let (discard, keep) = (main.clone(), main.clone());
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_2()
        .pl_2()
        .child(
            tagged("file-guard".to_string(), guard_message(path))
                .role(Role::Label)
                .text_color(danger)
                .child(guard_message(path)),
        )
        .child(
            button("file-guard-discard", discard_text)
                .text_color(danger)
                .on_click(move |_, window, cx| {
                    discard
                        .update(cx, |m, cx| m.answer_guard(project, true, window, cx))
                        .ok();
                }),
        )
        .child(
            button("file-guard-keep", "keep editing").on_click(move |_, window, cx| {
                keep.update(cx, |m, cx| m.answer_guard(project, false, window, cx))
                    .ok();
            }),
        )
        .into_any_element()
}

/// The disk moved under unsaved edits (task 2925, the web's bar): reload
/// (drop the edits) or keep mine. Neither takes the focus: the bar arrives
/// unasked, mid-typing.
fn render_disk_bar(main: &WeakEntity<Main>, project: i64, path: &str, cx: &App) -> AnyElement {
    use super::watch::{KEEP_MINE, RELOAD, conflict_message};
    let theme = cx.theme();
    let (danger, border) = (theme.danger, theme.border);
    let button = |id: &str, text: &str| {
        tagged(id.to_string(), text.to_string())
            .flex_none()
            .px_2()
            .rounded(theme.radius)
            .border_1()
            .border_color(border)
            .cursor_pointer()
            .hover(|s| s.bg(theme.list_active))
            .child(text.to_string())
    };
    let (reload, keep) = (main.clone(), main.clone());
    tagged("file-disk-conflict".to_string(), conflict_message(path))
        .role(Role::Group)
        .flex()
        .flex_wrap()
        .items_center()
        .gap_2()
        .child(
            tagged("file-disk-message".to_string(), conflict_message(path))
                .role(Role::Label)
                .text_color(danger)
                .child(conflict_message(path)),
        )
        .child(
            button("file-disk-reload", RELOAD)
                .text_color(danger)
                .on_click(move |_, window, cx| {
                    reload
                        .update(cx, |m, cx| m.answer_disk(project, true, window, cx))
                        .ok();
                }),
        )
        .child(
            button("file-disk-keep", KEEP_MINE).on_click(move |_, window, cx| {
                keep.update(cx, |m, cx| m.answer_disk(project, false, window, cx))
                    .ok();
            }),
        )
        .into_any_element()
}
