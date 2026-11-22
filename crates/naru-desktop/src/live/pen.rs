//! The whiteboard's pen (task 2984), a port of `LiveBoardPanel.tsx`'s pen and
//! `LiveHub.tsx`'s ink plumbing over the pure model in `crate::ink`.
//!
//! - **Drawing**: with the pen on, a drag on the board draws a stroke in
//!   `ink::INK_COLOR`; undo takes the newest stroke back, clear wipes the
//!   board. Ink is kept per board id in [`Pen::book`].
//! - **Where it is drawn**: a markdown board is GPUI's own, so the ink canvas
//!   sits inside its scrolled content (points are content coordinates and
//!   scroll with it). Every other kind is the native web view, which covers
//!   GPUI content in its bounds: while the pen is on or the board holds ink
//!   the screen shows a **still** of the web view instead
//!   (`crate::capture::web_snapshot`) with the ink over it.
//! - **Pictures**: an image pasted (⌘V with the board focused) or dropped on
//!   the board joins its ink, placed and moved and resized as the web does
//!   (`ink::place_image` / `move_image` / `resize_image`), removed with ×.
//! - **Saved**: each board's ink is restored from
//!   `GET /api/live/boards/{id}/ink-state` the first time it shows and saved
//!   with `PUT` 500 ms after an edit (one at a time per board, retried after
//!   5 s), in the web's wire shape, so the web page and the app share it.
//! - **Sent**: the next turn this client sends (typed, or heard through
//!   naru-audio) carries new ink as `ink: {board_id, png_base64}`, flattened
//!   from the still (a web board) or the window's own pixels under the board
//!   (a markdown board on screen), else the caption sheet; a send marks the
//!   carried ink sent (`ink::mark_sent`).
//! - **Frozen**: while a board holds unsent ink the strip's stepping, new
//!   board, zoom and fill are disabled and a newly pushed board does not take
//!   the view away (`ink::held_view`).

use super::{Live, board_tool};
use crate::Main;
use crate::icons::Glyph;
use crate::ink::{self, Backdrop, Book, Frame, InkImage, Point};
use crate::panels::{tagged, tip};
use crate::theme;
use crate::whiteboard::{self, Board};
use base64::Engine as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Bounds, ClipboardEntry, ClipboardItem, Context, CursorStyle, DispatchPhase,
    ExternalPaths, FocusHandle, InteractiveElement, IntoElement, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ParentElement, Pixels, Role, ScrollHandle,
    StatefulInteractiveElement, Styled, Task, WeakEntity, Window, div, img, px,
};
use serde_json::{Value, json};
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

/// How long after an edit a board's ink is saved, and the retry after a
/// failed save (the web's 500 ms and 5 s).
const SAVE_AFTER: Duration = Duration::from_millis(500);
const SAVE_RETRY: Duration = Duration::from_secs(5);

/// What the web says when a turn could not carry the drawing.
const DROPPED: &str =
    "your drawing could not be attached — it stays on the board for your next turn";

/// A web board's still: what the web view showed, and the frame the ink over
/// it is drawn against (the view's size, its scroll and zoom at the time).
struct Still {
    image: Arc<gpui::Image>,
    png: Arc<Vec<u8>>,
    frame: Frame,
}

/// The stroke being drawn, before the pen lifts.
struct Drawing {
    board: i64,
    points: Vec<Point>,
    frame: Frame,
}

#[derive(Clone, Copy, PartialEq)]
enum Grab {
    Move,
    Resize,
}

/// A picture being moved or resized (with the pen up).
struct PicDrag {
    board: i64,
    grab: Grab,
    start: gpui::Point<Pixels>,
    orig: InkImage,
    frame: Frame,
    /// The visible box's top left in content coordinates, unzoomed (a
    /// markdown board's from its scroll, a still's from its frame).
    origin: Point,
}

/// A turn waiting for the next render to read the window's pixels under a
/// markdown board (only a render has the window).
struct Awaiting {
    text: String,
    typed: bool,
}

pub(crate) struct Pen {
    pub(crate) book: Book,
    pub(crate) on: bool,
    /// A board this client just asked for: the pen opens once it shows.
    open_for: Option<i64>,
    drawing: Option<Drawing>,
    drag: Option<PicDrag>,
    stills: HashMap<i64, Still>,
    /// The board a still is on its way for, and the page a still failed for
    /// (not asked again until the page or the pen changes).
    still_asked: Option<i64>,
    still_failed: Option<String>,
    /// The page the web view last finished loading, as WebKit names it.
    loaded: Rc<std::cell::RefCell<Option<String>>>,
    requested: HashSet<i64>,
    restored: HashSet<i64>,
    timers: HashMap<i64, Task<()>>,
    saving: HashSet<i64>,
    resave: HashSet<i64>,
    /// Decoded pictures by their data URL's hash.
    pictures: HashMap<u64, Arc<gpui::Image>>,
    /// The board area's bounds in the window, from the last layout.
    area: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub(crate) md_scroll: ScrollHandle,
    pub(crate) focus: FocusHandle,
    awaiting: Vec<Awaiting>,
    /// A turn carrying the ink is on its way (or waiting for the window's
    /// pixels): another turn meanwhile goes without it, as the web's queued
    /// posts see the ink already sent.
    carrying: bool,
    _loads: Option<Task<()>>,
}

impl Pen {
    pub(crate) fn new(cx: &mut App) -> Pen {
        Pen {
            book: Book::new(),
            on: false,
            open_for: None,
            drawing: None,
            drag: None,
            stills: HashMap::new(),
            still_asked: None,
            still_failed: None,
            loaded: Default::default(),
            requested: HashSet::new(),
            restored: HashSet::new(),
            timers: HashMap::new(),
            saving: HashSet::new(),
            resave: HashSet::new(),
            pictures: HashMap::new(),
            area: Rc::new(Cell::new(None)),
            md_scroll: ScrollHandle::new(),
            focus: cx.focus_handle(),
            awaiting: Vec::new(),
            carrying: false,
            _loads: None,
        }
    }

    /// The board the layout is frozen for (unsent ink), if any.
    pub(crate) fn frozen(&self) -> Option<i64> {
        ink::frozen_board(&self.book)
    }

    fn has_ink(&self, id: i64) -> bool {
        self.book
            .get(&id)
            .is_some_and(|b| !b.strokes.is_empty() || !b.images.is_empty())
    }

    /// Whether board `id` shows as a still (a web board with the pen on or
    /// ink on it, once the still is in).
    pub(crate) fn still_showing(&self, id: i64) -> bool {
        self.stills.contains_key(&id)
    }

    /// The board area's size from the last layout (0 before the first).
    pub(crate) fn area_size(&self) -> (f32, f32) {
        self.area.get().map_or((0.0, 0.0), |a| {
            (f32::from(a.size.width), f32::from(a.size.height))
        })
    }

    /// The overlay's label for loki: the stroke and picture counts.
    pub(crate) fn ink_label(&self, id: i64) -> String {
        let ink = ink::board_ink(&self.book, id);
        format!(
            "ink: {} strokes, {} pictures{}",
            ink.strokes.len(),
            ink.images.len(),
            if ink::ink_is_new(&ink) {
                ", unsent"
            } else {
                ""
            }
        )
    }
}

fn hash(s: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}

/// A data URL's bytes (`data:<mime>;base64,<data>`).
fn data_url_bytes(src: &str) -> Option<(gpui::ImageFormat, Vec<u8>)> {
    let rest = src.strip_prefix("data:")?;
    let (mime, data) = rest.split_once(";base64,")?;
    let format = gpui::ImageFormat::from_mime_type(mime)?;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data)
        .ok()?;
    Some((format, bytes))
}

/// A picture's natural size, from its bytes.
fn natural_size(bytes: &[u8]) -> Option<ink::Size> {
    let (w, h) = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?
        .into_dimensions()
        .ok()?;
    Some(ink::Size {
        width: w as f32,
        height: h as f32,
    })
}

impl Main {
    /// The frame a new edit on board `id` is drawn against: a web board's
    /// still's, or a markdown board's area at its zoom (its points are
    /// content coordinates, so no scroll).
    fn ink_frame(&self, board: &Board) -> Option<Frame> {
        let pen = &self.live.pen;
        if whiteboard::is_markdown(board) {
            let area = pen.area.get()?;
            Some(Frame {
                width: f32::from(area.size.width),
                height: f32::from(area.size.height),
                scroll_left: 0.0,
                scroll_top: 0.0,
                zoom: self.live.board_zoom,
            })
        } else {
            pen.stills.get(&board.id).map(|s| s.frame)
        }
    }

    /// The visible box's top left in content coordinates, unzoomed: a
    /// markdown board's scroll, a still's frozen scroll.
    fn visible_origin(&self, board: &Board, frame: &Frame) -> Point {
        let zoom = frame.zoom.max(0.01);
        if whiteboard::is_markdown(board) {
            let offset = self.live.pen.md_scroll.offset();
            Point {
                x: -f32::from(offset.x) / zoom,
                y: -f32::from(offset.y) / zoom,
            }
        } else {
            Point {
                x: frame.scroll_left / zoom,
                y: frame.scroll_top / zoom,
            }
        }
    }

    /// The pen button.
    pub(crate) fn toggle_pen(&mut self, cx: &mut Context<Self>) {
        let pen = &mut self.live.pen;
        pen.on = !pen.on;
        pen.still_failed = None;
        pen.drawing = None;
        cx.notify();
    }

    /// Undo: the newest stroke on the board showing taken back.
    pub(crate) fn undo_ink(&mut self, cx: &mut Context<Self>) {
        let Some(board) = self.live.shown_board().cloned() else {
            return;
        };
        let Some(frame) = self.ink_frame(&board) else {
            return;
        };
        ink::undo_stroke(&mut self.live.pen.book, board.id, frame);
        self.ink_edited(board.id, cx);
    }

    /// Clear: every stroke and picture on the board showing wiped.
    pub(crate) fn clear_ink(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.live.shown_board().map(|b| b.id) else {
            return;
        };
        ink::clear_ink(&mut self.live.pen.book, id);
        self.ink_edited(id, cx);
    }

    fn ink_edited(&mut self, id: i64, cx: &mut Context<Self>) {
        self.schedule_ink_save(id, SAVE_AFTER, cx);
        cx.notify();
    }

    /// A new board this client asked for opens with the pen on.
    pub(crate) fn open_pen_for(&mut self, id: i64) {
        self.live.pen.open_for = Some(id);
    }

    fn pen_down(&mut self, board: i64, local: Point, frame: Frame, cx: &mut Context<Self>) {
        let pen = &mut self.live.pen;
        if !pen.on {
            return;
        }
        pen.drawing = Some(Drawing {
            board,
            points: vec![ink::content_point(local, &frame)],
            frame,
        });
        cx.notify();
    }

    /// A mouse move anywhere: extends the stroke or the picture drag.
    fn pen_move(
        &mut self,
        at: gpui::Point<Pixels>,
        origin: gpui::Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let pen = &mut self.live.pen;
        if let Some(drawing) = pen.drawing.as_mut() {
            let local = Point {
                x: f32::from(at.x - origin.x),
                y: f32::from(at.y - origin.y),
            };
            drawing
                .points
                .push(ink::content_point(local, &drawing.frame));
            cx.notify();
            return;
        }
        let Some(drag) = pen.drag.as_ref() else {
            return;
        };
        let zoom = drag.frame.zoom.max(0.01);
        let (dx, dy) = (
            f32::from(at.x - drag.start.x) / zoom,
            f32::from(at.y - drag.start.y) / zoom,
        );
        let bounds = ink::Size {
            width: drag.frame.width / zoom,
            height: drag.frame.height / zoom,
        };
        let next = match drag.grab {
            Grab::Move => ink::move_image(&drag.orig, dx, dy, bounds, drag.origin),
            Grab::Resize => ink::resize_image(&drag.orig, dx, dy, bounds),
        };
        let (board, frame) = (drag.board, drag.frame);
        ink::update_image(&mut pen.book, board, Arc::new(next), frame);
        self.ink_edited(board, cx);
    }

    fn pen_up(&mut self, cx: &mut Context<Self>) {
        let pen = &mut self.live.pen;
        pen.drag = None;
        let Some(drawing) = pen.drawing.take() else {
            return;
        };
        let stroke: ink::Stroke = Arc::from(drawing.points);
        ink::add_stroke(&mut pen.book, drawing.board, stroke, drawing.frame);
        self.ink_edited(drawing.board, cx);
    }

    fn picture_grab(&mut self, board: i64, id: i64, grab: Grab, at: gpui::Point<Pixels>) {
        let Some(b) = self.live.shown_board().cloned() else {
            return;
        };
        let Some(frame) = self.ink_frame(&b) else {
            return;
        };
        let origin = self.visible_origin(&b, &frame);
        let pen = &mut self.live.pen;
        if pen.on || b.id != board {
            return;
        }
        let Some(orig) = pen
            .book
            .get(&board)
            .and_then(|i| i.images.iter().find(|im| im.id == id))
            .map(|im| (**im).clone())
        else {
            return;
        };
        pen.drag = Some(PicDrag {
            board,
            grab,
            start: at,
            orig,
            frame,
            origin,
        });
    }

    fn picture_remove(&mut self, board: i64, id: i64, cx: &mut Context<Self>) {
        let Some(b) = self.live.shown_board().cloned().filter(|b| b.id == board) else {
            return;
        };
        let Some(frame) = self.ink_frame(&b) else {
            return;
        };
        ink::remove_image(&mut self.live.pen.book, board, id, frame);
        self.ink_edited(board, cx);
    }

    /// Pictures pasted or dropped on the board showing (`(mime, bytes)`):
    /// placed in the visible part of the board, then the pen goes up so they
    /// can be moved. Answers whether any was taken.
    fn add_pictures(&mut self, files: Vec<(String, Vec<u8>)>, cx: &mut Context<Self>) -> bool {
        let Some(board) = self.live.shown_board().cloned() else {
            return false;
        };
        let markdown = whiteboard::is_markdown(&board);
        // A web board takes pictures only over its still (the live view
        // covers whatever GPUI draws there).
        if !markdown && !self.live.pen.still_showing(board.id) {
            if !files.is_empty() {
                self.live.action_error =
                    Some("turn the pen on first: pictures go on the board's still".to_string());
                cx.notify();
            }
            return false;
        }
        let Some(frame) = self.ink_frame(&board) else {
            return false;
        };
        let zoom = frame.zoom.max(0.01);
        let origin = self.visible_origin(&board, &frame);
        let visible = ink::Size {
            width: frame.width / zoom,
            height: frame.height / zoom,
        };
        let mut took = false;
        for (mime, bytes) in files {
            let Some(natural) = natural_size(&bytes) else {
                continue;
            };
            let src = format!(
                "data:{mime};base64,{}",
                base64::engine::general_purpose::STANDARD.encode(&bytes)
            );
            let images = ink::board_ink(&self.live.pen.book, board.id).images;
            let placed = ink::place_image(natural, visible, images.len(), origin);
            let image = InkImage {
                id: ink::next_image_id(&images),
                src,
                x: placed.x,
                y: placed.y,
                width: placed.width,
                height: placed.height,
            };
            ink::add_image(&mut self.live.pen.book, board.id, Arc::new(image), frame);
            took = true;
        }
        if took {
            self.live.pen.on = false;
            self.ink_edited(board.id, cx);
        }
        took
    }

    /// ⌘V on the board: the clipboard's pictures, if it holds any.
    fn paste_pictures(&mut self, item: &ClipboardItem, cx: &mut Context<Self>) -> bool {
        let files: Vec<(String, Vec<u8>)> = item
            .entries()
            .iter()
            .filter_map(|e| match e {
                ClipboardEntry::Image(image) => {
                    Some((image.format.mime_type().to_string(), image.bytes.clone()))
                }
                _ => None,
            })
            .collect();
        !files.is_empty() && self.add_pictures(files, cx)
    }

    /// Image files dropped on the board.
    fn drop_pictures(&mut self, paths: &ExternalPaths, cx: &mut Context<Self>) {
        let files = paths
            .paths()
            .iter()
            .filter_map(|path| {
                let bytes = std::fs::read(path).ok()?;
                let format = image::guess_format(&bytes).ok()?;
                Some((format.to_mime_type().to_string(), bytes))
            })
            .collect();
        self.add_pictures(files, cx);
    }

    // ---- saved ink (the web's restoreInk / saveInk) ----

    fn restore_ink(&mut self, id: i64, cx: &mut Context<Self>) {
        let Some(serve) = self.live.serve.clone() else {
            return;
        };
        let path = format!("/api/live/boards/{id}/ink-state");
        let call = cx
            .background_executor()
            .spawn(async move { serve.get(&path).or_else(|_| serve.get(&path)).ok() });
        cx.spawn(async move |this, cx| {
            let answer = call.await;
            this.update(cx, |m, cx| {
                let pen = &mut m.live.pen;
                pen.restored.insert(id);
                let edited = pen.has_ink(id);
                if let Some(saved) = answer.as_ref().and_then(|v| ink::deserialize(&v["state"])) {
                    ink::hydrate(&mut pen.book, id, saved);
                }
                // Local edits made while the answer was on its way are not on
                // the server.
                if edited {
                    m.schedule_ink_save(id, SAVE_AFTER, cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn schedule_ink_save(&mut self, id: i64, delay: Duration, cx: &mut Context<Self>) {
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            this.update(cx, |m, cx| m.save_ink(id, cx)).ok();
        });
        self.live.pen.timers.insert(id, task);
    }

    fn save_ink(&mut self, id: i64, cx: &mut Context<Self>) {
        let pen = &mut self.live.pen;
        pen.timers.remove(&id);
        // Never before the restore settled: it would replace the saved ink.
        if !pen.restored.contains(&id) {
            return;
        }
        if pen.saving.contains(&id) {
            pen.resave.insert(id);
            return;
        }
        let Some(board) = pen.book.get(&id) else {
            return;
        };
        let Some(serve) = self.live.serve.clone() else {
            return;
        };
        let body = ink::serialize(board);
        pen.saving.insert(id);
        let path = format!("/api/live/boards/{id}/ink-state");
        let call = cx
            .background_executor()
            .spawn(async move { serve.put(&path, &body) });
        cx.spawn(async move |this, cx| {
            let answer = call.await;
            this.update(cx, |m, cx| {
                let pen = &mut m.live.pen;
                pen.saving.remove(&id);
                if answer.is_err() {
                    pen.resave.remove(&id);
                    m.schedule_ink_save(id, SAVE_RETRY, cx);
                } else if pen.resave.remove(&id) {
                    m.save_ink(id, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    // ---- the render-time sync ----

    /// Called from `sync_whiteboard` on every render (it has the window):
    /// opens the pen on a board just asked for, restores a board's saved ink
    /// the first time it shows, asks for or drops the web board's still, and
    /// reads the window for a turn waiting on a markdown board's pixels.
    pub(super) fn sync_pen(&mut self, on_live: bool, window: &mut Window, cx: &mut Context<Self>) {
        let shown = self.live.shown_board().cloned();
        let pen = &mut self.live.pen;
        if let (Some(want), Some(b)) = (pen.open_for, shown.as_ref())
            && b.id == want
        {
            pen.open_for = None;
            pen.on = true;
        }
        // The web view's load notices, once there is a view.
        if pen._loads.is_none()
            && let Some(loads) = self.live.surface.as_mut().and_then(|s| s.loads())
        {
            let loaded = self.live.pen.loaded.clone();
            self.live.pen._loads = Some(cx.spawn(async move |this, cx| {
                let mut loads = loads;
                use futures::StreamExt as _;
                while let Some(url) = loads.next().await {
                    *loaded.borrow_mut() = Some(url);
                    if this.update(cx, |_, cx| cx.notify()).is_err() {
                        break;
                    }
                }
            }));
        }
        // A turn waiting on a markdown board's pixels: read them now (the
        // board on screen, every bit of the ink inside the visible band), else
        // it goes with the flattened caption sheet.
        if !self.live.pen.awaiting.is_empty() {
            let waiting = std::mem::take(&mut self.live.pen.awaiting);
            let png = shown
                .as_ref()
                .filter(|b| on_live && whiteboard::is_markdown(b))
                .filter(|b| self.ink_on_screen(b))
                .and_then(|_| self.live.pen.area.get())
                .and_then(|area| crate::capture::window_area_png(window, area));
            for turn in waiting {
                self.post_ink_turn(turn.text, turn.typed, png.clone(), Some(window), cx);
            }
        }
        let pen = &mut self.live.pen;
        let Some(board) = shown else {
            pen.drawing = None;
            return;
        };
        if on_live && pen.requested.insert(board.id) {
            self.restore_ink(board.id, cx);
        }
        let pen = &mut self.live.pen;
        // A still is kept while its board has ink, and for the board showing
        // while the pen is on; without either the live view comes back.
        let (on, shown_id) = (pen.on, board.id);
        let keep: HashSet<i64> = pen
            .stills
            .keys()
            .copied()
            .filter(|id| pen.has_ink(*id) || (on && *id == shown_id))
            .collect();
        pen.stills.retain(|id, _| keep.contains(id));
        let web = !whiteboard::is_markdown(&board);
        let needs = web && (on || pen.has_ink(board.id));
        let url = self.live.surface_url.clone();
        if on_live
            && needs
            && !pen.stills.contains_key(&board.id)
            && pen.still_asked.is_none()
            && self.live.surface_visible
            && url.is_some()
            && *pen.loaded.borrow() == url
            && pen.still_failed != url
        {
            self.ask_still(board.id, url, cx);
        }
        // Restored unsent ink takes the frame the board shows at now.
        if ink::ink_is_new(&ink::board_ink(&self.live.pen.book, board.id))
            && self
                .live
                .pen
                .book
                .get(&board.id)
                .is_some_and(|b| b.frame.is_none())
            && let Some(frame) = self.ink_frame(&board)
        {
            ink::adopt_frame(&mut self.live.pen.book, board.id, frame);
        }
    }

    /// Whether every stroke and picture on markdown board `board` lies in
    /// the part of it scrolled into view (so the window's pixels hold it all).
    fn ink_on_screen(&self, board: &Board) -> bool {
        let Some(frame) = self.ink_frame(board) else {
            return false;
        };
        let zoom = frame.zoom.max(0.01);
        let top = self.visible_origin(board, &frame);
        let (w, h) = (frame.width / zoom, frame.height / zoom);
        let inside = |x: f32, y: f32| x >= top.x && y >= top.y && x <= top.x + w && y <= top.y + h;
        let ink = ink::board_ink(&self.live.pen.book, board.id);
        ink.strokes
            .iter()
            .flat_map(|s| s.iter())
            .all(|p| inside(p.x, p.y))
            && ink
                .images
                .iter()
                .all(|i| inside(i.x, i.y) && inside(i.x + i.width, i.y + i.height))
    }

    fn ask_still(&mut self, board: i64, url: Option<String>, cx: &mut Context<Self>) {
        let Some(surface) = self.live.surface.as_mut() else {
            return;
        };
        self.live.pen.still_asked = Some(board);
        let zoom = self.live.board_zoom;
        let (snap_tx, snap_rx) = futures::channel::oneshot::channel();
        let (scroll_tx, scroll_rx) = futures::channel::oneshot::channel();
        surface.scroll(
            cx,
            Box::new(move |at| {
                let _ = scroll_tx.send(at);
            }),
        );
        surface.snapshot(
            cx,
            Box::new(move |snap| {
                let _ = snap_tx.send(snap);
            }),
        );
        cx.spawn(async move |this, cx| {
            let scroll = scroll_rx.await.ok().flatten().unwrap_or((0.0, 0.0));
            let snap = snap_rx
                .await
                .unwrap_or_else(|_| Err("the snapshot was dropped".to_string()));
            let decoded = match snap {
                Ok(snap) => {
                    let (w, h) = (snap.width, snap.height);
                    cx.background_executor()
                        .spawn(async move { crate::capture::tiff_to_png(&snap.tiff) })
                        .await
                        .map(|(png, _, _)| (png, w, h))
                }
                Err(e) => Err(e),
            };
            this.update(cx, |m, cx| {
                let pen = &mut m.live.pen;
                pen.still_asked = None;
                // Only for the page it was taken of.
                if m.live.surface_url != url || m.live.shown_board().map(|b| b.id) != Some(board) {
                    cx.notify();
                    return;
                }
                match decoded {
                    Ok((png, width, height)) => {
                        let image =
                            Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Png, png.clone()));
                        let frame = Frame {
                            width,
                            height,
                            scroll_left: scroll.0 * zoom,
                            scroll_top: scroll.1 * zoom,
                            zoom,
                        };
                        m.live.pen.stills.insert(
                            board,
                            Still {
                                image,
                                png: Arc::new(png),
                                frame,
                            },
                        );
                    }
                    Err(why) => {
                        eprintln!("naru-desktop: whiteboard still: {why}");
                        m.live.pen.still_failed = url;
                        m.live.board_error =
                            Some(format!("The pen cannot draw on this board: {why}"));
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    // ---- sending (the web's postNow, for ink) ----

    /// A turn this client sends: with new ink it carries the flattened board,
    /// else it goes as before. Answers false when there is no new ink (the
    /// caller sends the plain turn itself).
    pub(super) fn send_with_ink(
        &mut self,
        text: &str,
        typed: bool,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.live.pen.carrying {
            return false;
        }
        let Some(pending) = ink::pending(&self.live.pen.book) else {
            return false;
        };
        self.live.pen.carrying = true;
        let board = self
            .live
            .boards
            .iter()
            .find(|b| b.id == pending.board_id)
            .cloned();
        let on_screen = self.live.shown_board().map(|b| b.id) == Some(pending.board_id)
            && self.live.pen.area.get().is_some();
        if board.as_ref().is_some_and(whiteboard::is_markdown) && on_screen {
            // The window's pixels are read on the next render.
            self.live.pen.awaiting.push(Awaiting {
                text: text.to_string(),
                typed,
            });
            cx.notify();
            return true;
        }
        self.post_ink_turn(text.to_string(), typed, None, window, cx);
        true
    }

    /// Posts `text` with the pending ink: `png` when the board's pixels (ink
    /// included) were read from the window, else flattened here from the
    /// still or the caption sheet. A flatten that fails sends the words alone
    /// and says so; the ink stays new for the next turn.
    fn post_ink_turn(
        &mut self,
        text: String,
        typed: bool,
        png: Option<Vec<u8>>,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        let Some(serve) = self.live.serve.clone() else {
            self.live.pen.carrying = false;
            if typed {
                self.live.sending = false;
            }
            return;
        };
        let mut pending = ink::pending(&self.live.pen.book);
        let board = pending.as_ref().and_then(|p| {
            self.live
                .boards
                .iter()
                .find(|b| b.id == p.board_id)
                .cloned()
        });
        let backdrop = match (&pending, &board) {
            (Some(p), _) if self.live.pen.stills.contains_key(&p.board_id) => Backdrop::Picture {
                png: self.live.pen.stills[&p.board_id].png.clone(),
            },
            (_, Some(b)) => Backdrop::Caption {
                text: ink::caption(b),
            },
            _ => Backdrop::Caption {
                text: "Whiteboard".to_string(),
            },
        };
        // The caption sheet of a markdown board is drawn in content
        // coordinates from its top: tall and wide enough for all of the ink.
        if png.is_none()
            && board.as_ref().is_some_and(whiteboard::is_markdown)
            && let Some(p) = pending.as_mut()
            && let Some(frame) = p.frame.as_mut()
        {
            let z = frame.zoom;
            let points = p.strokes.iter().flat_map(|s| s.iter().map(|q| (q.x, q.y)));
            let corners = p.images.iter().map(|i| (i.x + i.width, i.y + i.height));
            for (x, y) in points.chain(corners) {
                frame.width = frame.width.max(x * z + 16.0);
                frame.height = frame.height.max(y * z + 16.0);
            }
        }
        self.live.action_error = None;
        let carried = pending.clone();
        let call = cx.background_executor().spawn(async move {
            let drawn = match (&pending, png) {
                (None, _) => None,
                (Some(_), Some(png)) => Some(png),
                (Some(p), None) => p.frame.as_ref().and_then(|frame| {
                    ink::flatten_png(&backdrop, &p.strokes, &p.images, frame).ok()
                }),
            };
            let mut body = json!({ "text": text });
            if let (Some(p), Some(png)) = (&pending, &drawn) {
                body["ink"] = json!({
                    "board_id": p.board_id,
                    "png_base64": base64::engine::general_purpose::STANDARD.encode(png),
                });
            }
            let answer = serve.post("/api/live/utterance", &body);
            (
                answer,
                drawn.is_some(),
                pending.is_some() && drawn.is_none(),
            )
        });
        let finish = move |m: &mut Main,
                           (answer, sent_ink, dropped): (Result<Value, String>, bool, bool),
                           window: Option<&mut Window>,
                           cx: &mut Context<Main>| {
            if typed {
                m.live.sending = false;
            }
            m.live.pen.carrying = false;
            match answer {
                Ok(_) => {
                    if typed && let Some(window) = window {
                        let input = m.live.input.clone();
                        input.update(cx, |s, cx| s.set_value("", window, cx));
                    }
                    if sent_ink && let Some(p) = &carried {
                        ink::mark_sent(&mut m.live.pen.book, p.board_id, &p.strokes, &p.images);
                        m.schedule_ink_save(p.board_id, SAVE_AFTER, cx);
                    }
                    if dropped {
                        m.live.action_error = Some(DROPPED.to_string());
                    }
                }
                Err(e) => m.live.action_error = Some(e),
            }
            m.live_poll_now();
            cx.notify();
        };
        match window {
            Some(window) => {
                cx.spawn_in(window, async move |this, cx| {
                    let answer = call.await;
                    this.update_in(cx, |m, window, cx| finish(m, answer, Some(window), cx))
                        .ok();
                })
                .detach();
            }
            None => {
                cx.spawn(async move |this, cx| {
                    let answer = call.await;
                    this.update(cx, |m, cx| finish(m, answer, None, cx)).ok();
                })
                .detach();
            }
        }
    }
}

// ---- drawing ------------------------------------------------------------

/// The strip's pen, undo and clear (the last two only while the pen is on),
/// after new board and before the zoom, as the web's.
pub(super) fn pen_tools(main: &WeakEntity<Main>, live: &Live, cx: &App) -> Vec<AnyElement> {
    let Some(board) = live.shown_board() else {
        return Vec::new();
    };
    let p = theme::palette(cx).clone();
    let pen = &live.pen;
    let ink = ink::board_ink(&pen.book, board.id);
    let on = |f: fn(&mut Main, &mut Context<Main>)| {
        let main = main.clone();
        move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| {
            main.update(cx, f).ok();
        }
    };
    let mut out = vec![
        tip(
            board_tool(
                "live-board-pen",
                if pen.on {
                    "put the pen down"
                } else {
                    "draw on the whiteboard"
                },
                true,
                cx,
            ),
            if pen.on {
                "Stop drawing"
            } else {
                "Draw on the board"
            },
        )
        .role(Role::Switch)
        .when(pen.on, |d| {
            d.text_color(p.magenta).border_color(p.magenta.opacity(0.5))
        })
        .on_click(on(|m, cx| m.toggle_pen(cx)))
        .child(Glyph::Pen.icon(14.))
        .into_any_element(),
    ];
    if pen.on {
        let undo = !ink.strokes.is_empty();
        let clear = undo || !ink.images.is_empty();
        out.push(
            tip(
                board_tool("live-board-undo", "undo the last stroke", undo, cx),
                "Undo",
            )
            .on_click(on(|m, cx| m.undo_ink(cx)))
            .child(Glyph::Undo.icon(14.))
            .into_any_element(),
        );
        out.push(
            tip(
                board_tool("live-board-clear", "clear the ink", clear, cx),
                "Clear the ink",
            )
            .on_click(on(|m, cx| m.clear_ink(cx)))
            .child(Glyph::Clear.icon(14.))
            .into_any_element(),
        );
    }
    out
}

/// What a web board's area shows instead of the web view while it has a
/// still: the still at its own size, with the ink over it.
pub(super) fn still_view(main: &WeakEntity<Main>, live: &Live, cx: &App) -> Option<AnyElement> {
    let board = live.shown_board()?;
    if whiteboard::is_markdown(board) {
        return None;
    }
    let still = live.pen.stills.get(&board.id)?;
    let frame = still.frame;
    let p = theme::palette(cx);
    Some(
        tagged(
            "live-board-still".to_string(),
            format!("board {} still", board.id),
        )
        .role(Role::Group)
        .relative()
        .flex_1()
        .min_h(px(0.))
        .overflow_hidden()
        .bg(p.panel)
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .w(px(frame.width))
                .h(px(frame.height))
                .child(img(still.image.clone()).size_full())
                .child(overlay(main, live, board.id, frame, cx)),
        )
        .into_any_element(),
    )
}

/// The ink over a board: its pictures, then the strokes on a canvas that
/// takes the mouse while the pen is on. `frame` maps content coordinates to
/// the overlay's own (a markdown board's has no scroll: the overlay scrolls
/// with the content).
pub(super) fn overlay(
    main: &WeakEntity<Main>,
    live: &Live,
    board: i64,
    frame: Frame,
    cx: &App,
) -> AnyElement {
    let pen = &live.pen;
    let ink = ink::board_ink(&pen.book, board);
    let p = theme::palette(cx).clone();
    let on = pen.on;
    let zoom = frame.zoom;
    let pictures = ink.images.iter().filter_map(|image| {
        let picture = pen.pictures.get(&hash(&image.src))?.clone();
        let at = ink::frame_point(
            Point {
                x: image.x,
                y: image.y,
            },
            &frame,
        );
        let id = image.id;
        let (grab, resize, remove) = (main.clone(), main.clone(), main.clone());
        Some(
            tagged(
                format!("live-board-ink-image-{id}"),
                format!("picture {id}"),
            )
            .role(Role::Image)
            .absolute()
            .left(px(at.x))
            .top(px(at.y))
            .w(px(image.width * zoom))
            .h(px(image.height * zoom))
            .border_1()
            .border_color(gpui::white().opacity(0.35))
            .when(!on, |d| d.cursor(CursorStyle::ClosedHand))
            .on_mouse_down(MouseButton::Left, move |e, _, cx| {
                grab.update(cx, |m, _| m.picture_grab(board, id, Grab::Move, e.position))
                    .ok();
            })
            .child(img(picture).size_full())
            .when(!on, |d| {
                d.child(
                    tagged(
                        format!("live-board-ink-image-remove-{id}"),
                        "remove the picture",
                    )
                    .absolute()
                    .top(px(-10.))
                    .right(px(-10.))
                    .size(px(20.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .border_1()
                    .border_color(p.border)
                    .bg(p.bg.opacity(0.9))
                    .text_color(p.muted)
                    .cursor_pointer()
                    // On the press itself: the picture's own press (a move) must
                    // not see it, and a stopped press never becomes a click.
                    .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                        cx.stop_propagation();
                        remove
                            .update(cx, |m, cx| m.picture_remove(board, id, cx))
                            .ok();
                    })
                    .child("×"),
                )
                .child(
                    tagged(
                        format!("live-board-ink-image-handle-{id}"),
                        "resize the picture",
                    )
                    .absolute()
                    .right(px(-6.))
                    .bottom(px(-6.))
                    .size(px(12.))
                    .rounded(px(2.))
                    .bg(p.magenta)
                    .cursor(CursorStyle::ResizeUpLeftDownRight)
                    .on_mouse_down(MouseButton::Left, move |e, _, cx| {
                        cx.stop_propagation();
                        resize
                            .update(cx, |m, _| {
                                m.picture_grab(board, id, Grab::Resize, e.position)
                            })
                            .ok();
                    }),
                )
            }),
        )
    });
    let mut strokes: Vec<Vec<Point>> = ink.strokes.iter().map(|s| s.to_vec()).collect();
    if let Some(d) = pen.drawing.as_ref().filter(|d| d.board == board) {
        strokes.push(d.points.clone());
    }
    let color: gpui::Hsla = gpui::rgb(
        u32::from_str_radix(ink::INK_COLOR.trim_start_matches('#'), 16).unwrap_or(0xff2bd6),
    )
    .into();
    let main = main.clone();
    let canvas = gpui::canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let at = |q: Point| {
                let v = ink::frame_point(q, &frame);
                gpui::point(bounds.origin.x + px(v.x), bounds.origin.y + px(v.y))
            };
            for stroke in &strokes {
                if stroke.len() == 1 {
                    let c = at(stroke[0]);
                    let r = px(ink::INK_WIDTH / 2.);
                    window.paint_quad(
                        gpui::fill(
                            Bounds::new(gpui::point(c.x - r, c.y - r), gpui::size(r * 2., r * 2.)),
                            color,
                        )
                        .corner_radii(r),
                    );
                    continue;
                }
                let mut path = gpui::PathBuilder::stroke(px(ink::INK_WIDTH));
                for (i, q) in stroke.iter().enumerate() {
                    if i == 0 {
                        path.move_to(at(*q));
                    } else {
                        path.line_to(at(*q));
                    }
                }
                if let Ok(path) = path.build() {
                    window.paint_path(path, color);
                }
            }
            let down = main.clone();
            window.on_mouse_event(move |e: &MouseDownEvent, phase, _, cx| {
                if !on
                    || phase != DispatchPhase::Bubble
                    || e.button != MouseButton::Left
                    || !bounds.contains(&e.position)
                {
                    return;
                }
                let local = Point {
                    x: f32::from(e.position.x - bounds.origin.x),
                    y: f32::from(e.position.y - bounds.origin.y),
                };
                down.update(cx, |m, cx| m.pen_down(board, local, frame, cx))
                    .ok();
                cx.stop_propagation();
            });
            let moved = main.clone();
            window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                if phase != DispatchPhase::Bubble {
                    return;
                }
                // A release the window never saw ends the stroke or drag.
                if e.pressed_button != Some(MouseButton::Left) {
                    moved.update(cx, |m, cx| m.pen_up(cx)).ok();
                    return;
                }
                moved
                    .update(cx, |m, cx| m.pen_move(e.position, bounds.origin, cx))
                    .ok();
            });
            let up = main.clone();
            window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                if phase == DispatchPhase::Bubble {
                    up.update(cx, |m, cx| m.pen_up(cx)).ok();
                }
            });
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full();
    tagged("live-board-ink".to_string(), pen.ink_label(board))
        .role(Role::Group)
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .when(on, |d| d.occlude().cursor(CursorStyle::Crosshair))
        .children(pictures)
        .child(canvas)
        .into_any_element()
}

/// The board area's extras: the bounds probe (for a markdown board's frame
/// and the window read), focus (⌘V lands on the board after a click) and the
/// paste and drop of pictures.
pub(super) fn area<E: InteractiveElement + ParentElement + Styled + 'static>(
    el: E,
    main: &WeakEntity<Main>,
    live: &Live,
) -> E {
    let probe = live.pen.area.clone();
    let (paste, drop, focus) = (main.clone(), main.clone(), live.pen.focus.clone());
    el.key_context("LiveBoard")
        .track_focus(&live.pen.focus)
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            window.focus(&focus, cx);
        })
        .capture_action(move |_: &gpui_component::input::Paste, _, cx| {
            if let Some(item) = cx.read_from_clipboard()
                && paste
                    .update(cx, |m, cx| m.paste_pictures(&item, cx))
                    .unwrap_or(false)
            {
                cx.stop_propagation();
            }
        })
        .on_drop(move |paths: &ExternalPaths, _, cx| {
            drop.update(cx, |m, cx| m.drop_pictures(paths, cx)).ok();
        })
        .child(
            gpui::canvas(move |bounds, _, _| probe.set(Some(bounds)), |_, _, _, _| {})
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
        )
}

/// Decodes the pictures on the board showing that are not decoded yet.
pub(super) fn decode_pictures(live: &mut Live) {
    let Some(id) = live.shown_board().map(|b| b.id) else {
        return;
    };
    let Some(ink) = live.pen.book.get(&id) else {
        return;
    };
    for image in &ink.images {
        let key = hash(&image.src);
        if live.pen.pictures.contains_key(&key) {
            continue;
        }
        if let Some((format, bytes)) = data_url_bytes(&image.src) {
            live.pen
                .pictures
                .insert(key, Arc::new(gpui::Image::from_bytes(format, bytes)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_data_url_reads_back_its_bytes_and_format() {
        let src = format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode([1u8, 2, 3])
        );
        let (format, bytes) = data_url_bytes(&src).unwrap();
        assert_eq!(format, gpui::ImageFormat::Png);
        assert_eq!(bytes, vec![1, 2, 3]);
        assert!(data_url_bytes("data:text/plain;base64,AAAA").is_none());
        assert!(data_url_bytes("https://example.com/a.png").is_none());
    }
}
