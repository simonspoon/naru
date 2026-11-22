//! The whiteboard's pen (task 2984): the bookkeeping behind drawing on a
//! board, and the flatten that composes the board, the person's pictures and
//! their strokes into the PNG a turn carries. Pure: no GPUI, no I/O.
//!
//! The bookkeeping is a port of `frontend/src/liveInk.ts` and
//! `frontend/src/liveBoardImages.ts`, case for case. The web and the desktop
//! share the saved state on the server (`PUT /api/live/boards/{id}/ink-state`),
//! so [`serialize`] and [`deserialize`] speak exactly the web's wire shape.
//!
//! Ink is the person's, and local, until they speak: held per board id, kept
//! on the board after a send (the unsent mark is `dirty`), and the layout is
//! frozen at the first unsent change (`frame`) so strokes stay on what they
//! were drawn over. A [`Book`] is edited in place by `&mut` functions (the web
//! returns a new book; nothing here needs the old one). Strokes and images are
//! `Arc`s because [`mark_sent`] compares by identity, as the TS does.
//!
//! The flatten is the desktop's own (the web's is canvas code in
//! `LiveBoardPanel.tsx`): an SVG of the frozen frame, rasterized with resvg.

use crate::whiteboard::{self, Board, View};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock};

/// One sampled pointer position, in the content box's **content** coordinates
/// (unzoomed px, scroll included).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

/// One pen-down-to-pen-up line. Never mutated once drawn: undo and send both
/// compare strokes by identity (`Arc::ptr_eq`).
pub type Stroke = Arc<[Point]>;

/// One placed picture. Never mutated: a move or resize is a new object.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct InkImage {
    /// Unique among the board's images; the edit handle.
    pub id: i64,
    /// A data URL of the picture's bytes.
    pub src: String,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// The content box as it was when the first unsent change was made: the frozen
/// layout, and the size the flattened PNG is drawn at.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub width: f32,
    pub height: f32,
    pub scroll_left: f32,
    pub scroll_top: f32,
    /// The board's zoom. Points are stored unzoomed.
    pub zoom: f32,
}

/// One board's ink.
#[derive(Clone, Debug, Default)]
pub struct BoardInk {
    /// Everything drawn on the board, oldest first. A send does not take
    /// strokes off the board: the next turn carries the whole board again.
    pub strokes: Vec<Stroke>,
    /// Pictures dropped or pasted onto the board, oldest first.
    pub images: Vec<Arc<InkImage>>,
    /// Whether anything changed since the last turn that carried this board.
    pub dirty: bool,
    /// The frozen layout: present exactly while `dirty` (a board restored from
    /// the server adopts its frame on first sight, [`adopt_frame`]).
    pub frame: Option<Frame>,
}

/// Every board's ink, by board id.
pub type Book = BTreeMap<i64, BoardInk>;

/// One board's ink (a clone), blank when the book holds none.
pub fn board_ink(book: &Book, board_id: i64) -> BoardInk {
    book.get(&board_id).cloned().unwrap_or_default()
}

/// Whether a board carries ink the agent has not seen.
pub fn ink_is_new(ink: &BoardInk) -> bool {
    ink.dirty && (!ink.strokes.is_empty() || !ink.images.is_empty())
}

/// The board after an edit: unsent, frozen at `frame` unless it already was.
/// An edit that leaves nothing makes it blank (clean and unfrozen).
fn edited(
    ink: &BoardInk,
    strokes: Vec<Stroke>,
    images: Vec<Arc<InkImage>>,
    frame: Frame,
) -> BoardInk {
    if strokes.is_empty() && images.is_empty() {
        return BoardInk::default();
    }
    BoardInk {
        strokes,
        images,
        dirty: true,
        frame: Some(if ink.dirty {
            ink.frame.unwrap_or(frame)
        } else {
            frame
        }),
    }
}

/// A stroke drawn. The first unsent change freezes the layout at `frame`;
/// later ones keep it. A stroke with no points drew nothing.
pub fn add_stroke(book: &mut Book, board_id: i64, stroke: Stroke, frame: Frame) {
    if stroke.is_empty() {
        return;
    }
    let ink = board_ink(book, board_id);
    let mut strokes = ink.strokes.clone();
    strokes.push(stroke);
    let next = edited(&ink, strokes, ink.images.clone(), frame);
    book.insert(board_id, next);
}

/// A picture dropped or pasted on; freezes the layout like the first stroke.
pub fn add_image(book: &mut Book, board_id: i64, image: Arc<InkImage>, frame: Frame) {
    let ink = board_ink(book, board_id);
    let mut images = ink.images.clone();
    images.push(image);
    let next = edited(&ink, ink.strokes.clone(), images, frame);
    book.insert(board_id, next);
}

/// A placed picture replaced by its moved or resized self, by id. An unknown
/// id changes nothing.
pub fn update_image(book: &mut Book, board_id: i64, image: Arc<InkImage>, frame: Frame) {
    let ink = board_ink(book, board_id);
    if !ink.images.iter().any(|it| it.id == image.id) {
        return;
    }
    let images = ink
        .images
        .iter()
        .map(|it| {
            if it.id == image.id {
                image.clone()
            } else {
                it.clone()
            }
        })
        .collect();
    let next = edited(&ink, ink.strokes.clone(), images, frame);
    book.insert(board_id, next);
}

/// A placed picture taken off the board. An unknown id changes nothing.
pub fn remove_image(book: &mut Book, board_id: i64, image_id: i64, frame: Frame) {
    let ink = board_ink(book, board_id);
    let images: Vec<_> = ink
        .images
        .iter()
        .filter(|it| it.id != image_id)
        .cloned()
        .collect();
    if images.len() == ink.images.len() {
        return;
    }
    let next = edited(&ink, ink.strokes.clone(), images, frame);
    book.insert(board_id, next);
}

/// The newest stroke taken back, even one a turn already carried.
pub fn undo_stroke(book: &mut Book, board_id: i64, frame: Frame) {
    let ink = board_ink(book, board_id);
    if ink.strokes.is_empty() {
        return;
    }
    let strokes = ink.strokes[..ink.strokes.len() - 1].to_vec();
    let next = edited(&ink, strokes, ink.images.clone(), frame);
    book.insert(board_id, next);
}

/// Every stroke and image on a board wiped; nothing is unsent afterwards.
pub fn clear_ink(book: &mut Book, board_id: i64) {
    if let Some(ink) = book.get_mut(&board_id) {
        *ink = BoardInk::default();
    }
}

/// A turn carrying `strokes` and `images` was sent. The board stays; only the
/// unsent mark and the freeze go, unless the board changed while the turn was
/// on its way ("changed" is by identity: the carried members must be exactly
/// the board's now).
pub fn mark_sent(book: &mut Book, board_id: i64, strokes: &[Stroke], images: &[Arc<InkImage>]) {
    let Some(ink) = book.get_mut(&board_id) else {
        return;
    };
    if !ink.dirty {
        return;
    }
    let same = ink.strokes.len() == strokes.len()
        && ink.images.len() == images.len()
        && ink
            .strokes
            .iter()
            .zip(strokes)
            .all(|(a, b)| Arc::ptr_eq(a, b))
        && ink
            .images
            .iter()
            .zip(images)
            .all(|(a, b)| Arc::ptr_eq(a, b));
    if same {
        ink.dirty = false;
        ink.frame = None;
    }
}

/// An unsent board with no frame yet (restored from the server) takes the
/// layout as it stands now.
pub fn adopt_frame(book: &mut Book, board_id: i64, frame: Frame) {
    if let Some(ink) = book.get_mut(&board_id)
        && ink_is_new(ink)
        && ink.frame.is_none()
    {
        ink.frame = Some(frame);
    }
}

/// What the server keeps for a board: the web's exact wire shape.
pub fn serialize(ink: &BoardInk) -> Value {
    json!({
        "v": 1,
        "strokes": ink.strokes.iter().map(|s| s.iter().collect::<Vec<_>>()).collect::<Vec<_>>(),
        "images": ink.images.iter().map(|i| i.as_ref()).collect::<Vec<_>>(),
        "dirty": ink.dirty,
    })
}

fn number(v: &Value, key: &str) -> Option<f32> {
    v.get(key)?.as_f64().map(|n| n as f32)
}

fn parse_point(v: &Value) -> Option<Point> {
    Some(Point {
        x: number(v, "x")?,
        y: number(v, "y")?,
    })
}

fn parse_image(v: &Value) -> Option<InkImage> {
    let id = v.get("id")?;
    let src = v.get("src")?.as_str()?;
    if !src.starts_with("data:image/") {
        return None;
    }
    Some(InkImage {
        id: id.as_i64().or_else(|| id.as_f64().map(|n| n as i64))?,
        src: src.to_string(),
        x: number(v, "x")?,
        y: number(v, "y")?,
        width: number(v, "width")?,
        height: number(v, "height")?,
    })
}

/// A saved board's ink, or `None` for anything that is not one. Tolerant by
/// design: bad strokes and images are filtered, and a bad saved state costs
/// the board its ink, never the app. The restored board has no frame.
pub fn deserialize(raw: &Value) -> Option<BoardInk> {
    let strokes: Vec<Stroke> = raw
        .get("strokes")?
        .as_array()?
        .iter()
        .filter_map(|s| {
            let pts: Option<Vec<Point>> = s.as_array()?.iter().map(parse_point).collect();
            pts.filter(|p| !p.is_empty()).map(Stroke::from)
        })
        .collect();
    let images: Vec<Arc<InkImage>> = raw
        .get("images")?
        .as_array()?
        .iter()
        .filter_map(|i| parse_image(i).map(Arc::new))
        .collect();
    if strokes.is_empty() && images.is_empty() {
        return None;
    }
    Some(BoardInk {
        strokes,
        images,
        dirty: raw.get("dirty").and_then(Value::as_bool) == Some(true),
        frame: None,
    })
}

/// A board's saved ink joined to the book. Where the book holds nothing for
/// the board the saved ink simply joins; where it holds edits made while the
/// answer was on its way, saved strokes and images come first and local ones
/// after (an image id the book already holds wins), and the board is unsent
/// if either side was.
pub fn hydrate(book: &mut Book, board_id: i64, saved: BoardInk) {
    let merged = match book.get(&board_id) {
        Some(local) if !local.strokes.is_empty() || !local.images.is_empty() => {
            let mut strokes = saved.strokes;
            strokes.extend(local.strokes.iter().cloned());
            let mut images: Vec<_> = saved
                .images
                .into_iter()
                .filter(|i| !local.images.iter().any(|l| l.id == i.id))
                .collect();
            images.extend(local.images.iter().cloned());
            BoardInk {
                strokes,
                images,
                dirty: local.dirty || saved.dirty,
                frame: if local.dirty { local.frame } else { None },
            }
        }
        _ => saved,
    };
    book.insert(board_id, merged);
}

/// The unsent ink the next turn should carry: exactly which strokes and
/// images, so a send marks those and not whatever is drawn by the time it
/// lands.
#[derive(Clone, Debug)]
pub struct Pending {
    pub board_id: i64,
    pub strokes: Vec<Stroke>,
    pub images: Vec<Arc<InkImage>>,
    pub frame: Option<Frame>,
}

/// The first board (ascending id) with unsent ink, or `None`.
pub fn pending(book: &Book) -> Option<Pending> {
    book.iter()
        .find(|(_, ink)| ink_is_new(ink))
        .map(|(id, ink)| Pending {
            board_id: *id,
            strokes: ink.strokes.clone(),
            images: ink.images.clone(),
            frame: ink.frame,
        })
}

/// The board the layout is frozen for, or `None`.
pub fn frozen_board(book: &Book) -> Option<i64> {
    pending(book).map(|p| p.board_id)
}

/// Drops the ink of boards no longer in the conversation's history.
pub fn prune(book: &mut Book, live_ids: &[i64]) {
    book.retain(|id, _| live_ids.contains(id));
}

/// `whiteboard::view_for`, held while a board is frozen for ink: a newly
/// pushed board does not take the panel away from the one being drawn on. The
/// view stays on that board by id, and `seen` is left alone.
pub fn held_view(view: &View, boards: &[Board], held: Option<i64>) -> View {
    if let Some(id) = held
        && let Some(index) = boards.iter().position(|b| b.id == id)
    {
        return if view.index == Some(index) {
            view.clone()
        } else {
            View {
                index: Some(index),
                seen: view.seen,
            }
        };
    }
    whiteboard::view_for(view, boards)
}

/// The caption strip's words: the board's name and its kind.
pub fn caption(board: &Board) -> String {
    format!("{} · {}", whiteboard::name(board), board.kind)
}

/// A point in content coordinates, where it lands in the frozen frame.
pub fn frame_point(p: Point, frame: &Frame) -> Point {
    Point {
        x: p.x * frame.zoom - frame.scroll_left,
        y: p.y * frame.zoom - frame.scroll_top,
    }
}

/// The inverse of [`frame_point`]: a point in the frame (a pointer position)
/// as content coordinates.
pub fn content_point(local: Point, frame: &Frame) -> Point {
    Point {
        x: (local.x + frame.scroll_left) / frame.zoom,
        y: (local.y + frame.scroll_top) / frame.zoom,
    }
}

/// The pen's colour.
pub const INK_COLOR: &str = "#ff2bd6";
/// The pen's width, px.
pub const INK_WIDTH: f32 = 3.0;
/// The server's `LIVE_INK_MAX` (8 MiB decoded), mirrored: a flatten whose PNG
/// would be refused is redrawn at 1x.
pub const INK_MAX_BYTES: usize = 8 * 1024 * 1024;

// ---- pictures (a port of `liveBoardImages.ts`) ---------------------------

/// A width and a height.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Size {
    pub width: f32,
    pub height: f32,
}

/// The smallest an image may be resized to, px on the shorter edge.
pub const MIN_IMAGE_EDGE: f32 = 32.0;
/// How much of an image must stay inside the board when it is moved, px.
pub const IMAGE_GRAB: f32 = 24.0;
/// A freshly placed image takes at most this share of the board's box.
const FIT_SHARE: f32 = 0.6;
/// Each image already on the board shifts the next one by this much.
const CASCADE: f32 = 24.0;

/// JS `Math.round`: halves go up.
fn round(v: f32) -> f32 {
    (v + 0.5).floor()
}

/// An id no image on the board has.
pub fn next_image_id(images: &[Arc<InkImage>]) -> i64 {
    images.iter().map(|i| i.id).fold(0, i64::max) + 1
}

/// Where a newly dropped picture lands (`x`, `y`, `width`, `height` of the
/// new [`InkImage`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// Where a newly dropped picture lands: scaled down (never up) to fit within
/// 60% of the visible `box_`, centred, shifted by `count` cascade steps for the
/// images already there, and kept inside. `origin` is the box's top-left in
/// content coordinates.
pub fn place_image(natural: Size, box_: Size, count: usize, origin: Point) -> Placement {
    let nw = natural.width.max(1.0);
    let nh = natural.height.max(1.0);
    let scale = 1.0_f32
        .min(box_.width * FIT_SHARE / nw)
        .min(box_.height * FIT_SHARE / nh);
    let width = round(nw * scale).max(1.0);
    let height = round(nh * scale).max(1.0);
    let shift = (count % 8) as f32 * CASCADE;
    let x = round((box_.width - width) / 2.0) + shift;
    let y = round((box_.height - height) / 2.0) + shift;
    Placement {
        width,
        height,
        x: origin.x + x.min(box_.width - width).max(0.0),
        y: origin.y + y.min(box_.height - height).max(0.0),
    }
}

/// `image` moved by (`dx`, `dy`), kept so at least [`IMAGE_GRAB`] px of it
/// stays inside `bounds` (the content box's visible size at `origin`).
pub fn move_image(image: &InkImage, dx: f32, dy: f32, bounds: Size, origin: Point) -> InkImage {
    let grab = |extent: f32| IMAGE_GRAB.min(extent);
    let x = (origin.x + bounds.width - grab(image.width))
        .min((origin.x - image.width + grab(image.width)).max(image.x + dx));
    let y = (origin.y + bounds.height - grab(image.height))
        .min((origin.y - image.height + grab(image.height)).max(image.y + dy));
    InkImage {
        x,
        y,
        ..image.clone()
    }
}

/// `image` resized from its bottom-right corner dragged by (`dx`, `dy`),
/// keeping its aspect ratio: the width follows the average of the two drags
/// (the vertical one converted through the aspect), clamped between
/// [`MIN_IMAGE_EDGE`] on the shorter edge and four times the `bounds` on the
/// longer. The top-left corner stays.
pub fn resize_image(image: &InkImage, dx: f32, dy: f32, bounds: Size) -> InkImage {
    let aspect = image.width / image.height.max(1.0);
    let wanted = image.width + (dx + dy * aspect) / 2.0;
    let min_width = if aspect >= 1.0 {
        MIN_IMAGE_EDGE * aspect
    } else {
        MIN_IMAGE_EDGE
    };
    let max_width = min_width.max(bounds.width.max(bounds.height * aspect) * 4.0);
    let width = round(wanted.max(min_width).min(max_width));
    InkImage {
        width,
        height: round(width / aspect).max(1.0),
        ..image.clone()
    }
}

// ---- the flatten ---------------------------------------------------------

/// What lies under the ink in the flattened PNG.
#[derive(Clone, Debug)]
pub enum Backdrop {
    /// The board's own pixels, a PNG of any size, stretched over the frame.
    Picture { png: Arc<Vec<u8>> },
    /// A board nothing can read back: the web's caption sheet.
    Caption { text: String },
}

fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c => out.push(c),
        }
    }
    out
}

/// The flattened board as an SVG of `frame`'s size: the backdrop, the
/// pictures over it (under the strokes), then the strokes in [`INK_COLOR`].
pub fn flatten_svg(
    backdrop: &Backdrop,
    strokes: &[Stroke],
    images: &[Arc<InkImage>],
    frame: &Frame,
) -> String {
    use base64::Engine as _;
    use std::fmt::Write as _;
    let (w, h) = (frame.width, frame.height);
    let mut s = String::new();
    let _ = write!(
        s,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}">"#
    );
    match backdrop {
        Backdrop::Picture { png } => {
            let b64 = base64::engine::general_purpose::STANDARD.encode(png.as_slice());
            let _ = write!(
                s,
                r#"<image x="0" y="0" width="{w}" height="{h}" preserveAspectRatio="none" href="data:image/png;base64,{b64}"/>"#
            );
        }
        Backdrop::Caption { text } => {
            let clip = (w - 20.0).max(0.0);
            let _ = write!(
                s,
                concat!(
                    r##"<rect width="{w}" height="{h}" fill="#060a10"/>"##,
                    r##"<rect width="{w}" height="32" fill="#0e1722"/>"##,
                    r#"<clipPath id="cap"><rect x="10" y="0" width="{clip}" height="32"/></clipPath>"#,
                    r##"<text x="10" y="16" clip-path="url(#cap)" font-family="sans-serif" font-size="14" dominant-baseline="central" fill="#b8dde8">{t}</text>"##
                ),
                w = w,
                h = h,
                clip = clip,
                t = esc(text),
            );
        }
    }
    for image in images {
        let o = frame_point(
            Point {
                x: image.x,
                y: image.y,
            },
            frame,
        );
        let _ = write!(
            s,
            r#"<image x="{}" y="{}" width="{}" height="{}" preserveAspectRatio="none" href="{}"/>"#,
            o.x,
            o.y,
            image.width * frame.zoom,
            image.height * frame.zoom,
            esc(&image.src),
        );
    }
    for stroke in strokes {
        let pts: Vec<Point> = stroke.iter().map(|p| frame_point(*p, frame)).collect();
        match pts.as_slice() {
            [] => {}
            [p] => {
                let _ = write!(
                    s,
                    r#"<circle cx="{}" cy="{}" r="{}" fill="{INK_COLOR}"/>"#,
                    p.x,
                    p.y,
                    INK_WIDTH / 2.0
                );
            }
            pts => {
                let list: Vec<String> = pts.iter().map(|p| format!("{},{}", p.x, p.y)).collect();
                let _ = write!(
                    s,
                    r#"<polyline points="{}" fill="none" stroke="{INK_COLOR}" stroke-width="{INK_WIDTH}" stroke-linecap="round" stroke-linejoin="round"/>"#,
                    list.join(" ")
                );
            }
        }
    }
    s.push_str("</svg>");
    s
}

fn fonts() -> Arc<resvg::usvg::fontdb::Database> {
    static DB: OnceLock<Arc<resvg::usvg::fontdb::Database>> = OnceLock::new();
    DB.get_or_init(|| {
        let mut db = resvg::usvg::fontdb::Database::new();
        db.load_system_fonts();
        Arc::new(db)
    })
    .clone()
}

fn rasterize(svg: &str, scale: f32) -> Result<Vec<u8>, String> {
    use resvg::{tiny_skia, usvg};
    let opt = usvg::Options {
        fontdb: fonts(),
        ..usvg::Options::default()
    };
    let tree =
        usvg::Tree::from_str(svg, &opt).map_err(|e| format!("the ink did not parse: {e}"))?;
    let size = tree.size();
    let w = ((size.width() * scale).round() as u32).max(1);
    let h = ((size.height() * scale).round() as u32).max(1);
    let mut pixmap = tiny_skia::Pixmap::new(w, h).ok_or("the ink has no size")?;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    pixmap
        .encode_png()
        .map_err(|e| format!("the ink did not encode: {e}"))
}

/// The flattened board as a PNG at 2x, redrawn at 1x when that would exceed
/// [`INK_MAX_BYTES`]. Synchronous (system fonts load on first use); callers
/// run it off the main thread.
pub fn flatten_png(
    backdrop: &Backdrop,
    strokes: &[Stroke],
    images: &[Arc<InkImage>],
    frame: &Frame,
) -> Result<Vec<u8>, String> {
    let svg = flatten_svg(backdrop, strokes, images, frame);
    let png = rasterize(&svg, 2.0)?;
    if png.len() <= INK_MAX_BYTES {
        return Ok(png);
    }
    rasterize(&svg, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: Frame = Frame {
        width: 600.0,
        height: 400.0,
        scroll_left: 0.0,
        scroll_top: 120.0,
        zoom: 1.0,
    };
    const LATER: Frame = Frame {
        width: 900.0,
        height: 700.0,
        scroll_left: 0.0,
        scroll_top: 0.0,
        zoom: 1.0,
    };

    fn stroke(x: f32) -> Stroke {
        Stroke::from(vec![Point { x, y: 1.0 }, Point { x: x + 1.0, y: 2.0 }])
    }

    fn picture(id: i64) -> Arc<InkImage> {
        Arc::new(InkImage {
            id,
            src: "data:image/png;base64,AAAA".into(),
            x: 10.0,
            y: 10.0,
            width: 100.0,
            height: 50.0,
        })
    }

    fn board(id: i64) -> Board {
        Board {
            id,
            kind: "markdown".into(),
            title: Some("the plan".into()),
            pinned_at: None,
        }
    }

    fn strokes_of(book: &Book, id: i64) -> Vec<Stroke> {
        board_ink(book, id).strokes
    }

    #[test]
    fn adds_undoes_and_clears_one_board_at_a_time() {
        let (a, b) = (stroke(1.0), stroke(2.0));
        let mut book = Book::new();
        add_stroke(&mut book, 7, a.clone(), FRAME);
        add_stroke(&mut book, 7, b.clone(), FRAME);
        assert_eq!(strokes_of(&book, 7), vec![a.clone(), b]);
        assert!(strokes_of(&book, 8).is_empty());
        undo_stroke(&mut book, 7, FRAME);
        assert_eq!(strokes_of(&book, 7), vec![a]);
        clear_ink(&mut book, 7);
        assert!(strokes_of(&book, 7).is_empty());
        assert_eq!(frozen_board(&book), None);
    }

    #[test]
    fn ignores_an_empty_stroke_and_an_undo_with_nothing_to_undo() {
        let mut book = Book::new();
        add_stroke(&mut book, 7, Stroke::from(Vec::new()), FRAME);
        undo_stroke(&mut book, 7, FRAME);
        clear_ink(&mut book, 7);
        assert!(book.is_empty());
    }

    #[test]
    fn freezes_at_the_first_frame_and_keeps_it() {
        let mut book = Book::new();
        add_stroke(&mut book, 7, stroke(1.0), FRAME);
        add_stroke(&mut book, 7, stroke(2.0), LATER);
        assert_eq!(board_ink(&book, 7).frame, Some(FRAME));
        assert_eq!(frozen_board(&book), Some(7));
    }

    #[test]
    fn is_clean_again_once_every_stroke_is_undone() {
        let mut book = Book::new();
        add_stroke(&mut book, 7, stroke(1.0), FRAME);
        undo_stroke(&mut book, 7, FRAME);
        assert!(!ink_is_new(&board_ink(&book, 7)));
        assert_eq!(frozen_board(&book), None);
        assert!(pending(&book).is_none());
    }

    #[test]
    fn keeps_the_strokes_after_a_send_clearing_only_the_mark_and_the_freeze() {
        let a = stroke(1.0);
        let mut book = Book::new();
        add_stroke(&mut book, 7, a.clone(), FRAME);
        let p = pending(&book).unwrap();
        assert_eq!(p.board_id, 7);
        mark_sent(&mut book, 7, &p.strokes, &p.images);
        assert!(pending(&book).is_none());
        assert_eq!(frozen_board(&book), None);
        assert_eq!(board_ink(&book, 7).frame, None);
        assert_eq!(strokes_of(&book, 7), vec![a]);
    }

    #[test]
    fn stays_dirty_and_frozen_when_more_was_drawn_in_flight() {
        let mut book = Book::new();
        add_stroke(&mut book, 7, stroke(1.0), FRAME);
        let sent = pending(&book).unwrap().strokes;
        add_stroke(&mut book, 7, stroke(2.0), LATER);
        mark_sent(&mut book, 7, &sent, &[]);
        assert_eq!(frozen_board(&book), Some(7));
        assert_eq!(board_ink(&book, 7).frame, Some(FRAME));
        assert_eq!(pending(&book).unwrap().strokes.len(), 2);
    }

    #[test]
    fn mark_sent_compares_by_identity_not_by_value() {
        let mut book = Book::new();
        add_stroke(&mut book, 7, stroke(1.0), FRAME);
        let lookalike = vec![stroke(1.0)];
        mark_sent(&mut book, 7, &lookalike, &[]);
        assert_eq!(frozen_board(&book), Some(7));
    }

    #[test]
    fn makes_the_second_send_cumulative_with_a_fresh_freeze() {
        let (a, b) = (stroke(1.0), stroke(2.0));
        let mut book = Book::new();
        add_stroke(&mut book, 7, a.clone(), FRAME);
        let p = pending(&book).unwrap();
        mark_sent(&mut book, 7, &p.strokes, &p.images);
        add_stroke(&mut book, 7, b.clone(), LATER);
        assert_eq!(board_ink(&book, 7).frame, Some(LATER));
        assert_eq!(pending(&book).unwrap().strokes, vec![a.clone(), b.clone()]);
        let p = pending(&book).unwrap();
        mark_sent(&mut book, 7, &p.strokes, &p.images);
        assert!(pending(&book).is_none());
        assert_eq!(strokes_of(&book, 7), vec![a, b]);
    }

    #[test]
    fn counts_an_undo_of_a_sent_stroke_as_a_change_to_send() {
        let (a, b) = (stroke(1.0), stroke(2.0));
        let mut book = Book::new();
        add_stroke(&mut book, 7, a.clone(), FRAME);
        add_stroke(&mut book, 7, b, FRAME);
        let p = pending(&book).unwrap();
        mark_sent(&mut book, 7, &p.strokes, &p.images);
        undo_stroke(&mut book, 7, LATER);
        assert_eq!(frozen_board(&book), Some(7));
        assert_eq!(pending(&book).unwrap().strokes, vec![a]);
        assert_eq!(board_ink(&book, 7).frame, Some(LATER));
    }

    #[test]
    fn clearing_a_sent_board_or_one_cleared_in_flight_leaves_nothing_to_send() {
        let mut book = Book::new();
        add_stroke(&mut book, 7, stroke(1.0), FRAME);
        let sent = pending(&book).unwrap().strokes;
        clear_ink(&mut book, 7);
        mark_sent(&mut book, 7, &sent, &[]);
        assert_eq!(frozen_board(&book), None);
        assert!(pending(&book).is_none());
    }

    #[test]
    fn images_make_the_board_dirty_and_freeze_it_like_a_stroke() {
        let a = picture(1);
        let mut book = Book::new();
        add_image(&mut book, 7, a.clone(), FRAME);
        assert!(ink_is_new(&board_ink(&book, 7)));
        assert_eq!(board_ink(&book, 7).frame, Some(FRAME));
        assert_eq!(frozen_board(&book), Some(7));
        assert_eq!(pending(&book).unwrap().images, vec![a]);
        add_image(&mut book, 7, picture(2), LATER);
        assert_eq!(board_ink(&book, 7).frame, Some(FRAME));
    }

    #[test]
    fn images_hold_the_freeze_after_every_stroke_is_undone() {
        let mut book = Book::new();
        add_image(&mut book, 7, picture(1), FRAME);
        add_stroke(&mut book, 7, stroke(1.0), FRAME);
        undo_stroke(&mut book, 7, FRAME);
        assert_eq!(frozen_board(&book), Some(7));
        remove_image(&mut book, 7, 1, FRAME);
        assert_eq!(frozen_board(&book), None);
    }

    #[test]
    fn updates_images_by_id_and_an_unknown_id_changes_nothing() {
        let mut book = Book::new();
        add_image(&mut book, 7, picture(1), FRAME);
        let moved = Arc::new(InkImage {
            x: 99.0,
            ..(*picture(1)).clone()
        });
        update_image(&mut book, 7, moved.clone(), FRAME);
        assert_eq!(board_ink(&book, 7).images, vec![moved]);
        let before = board_ink(&book, 7);
        update_image(&mut book, 7, picture(5), LATER);
        remove_image(&mut book, 7, 5, LATER);
        let after = board_ink(&book, 7);
        assert_eq!(after.images, before.images);
        assert_eq!(after.frame, before.frame);
    }

    #[test]
    fn images_stay_after_a_send_and_moving_one_is_a_new_unsent_change() {
        let mut book = Book::new();
        add_image(&mut book, 7, picture(1), FRAME);
        add_stroke(&mut book, 7, stroke(1.0), FRAME);
        let p = pending(&book).unwrap();
        mark_sent(&mut book, 7, &p.strokes, &p.images);
        assert_eq!(frozen_board(&book), None);
        assert_eq!(board_ink(&book, 7).images.len(), 1);
        let moved = Arc::new(InkImage {
            x: 50.0,
            ..(*picture(1)).clone()
        });
        update_image(&mut book, 7, moved.clone(), LATER);
        assert_eq!(frozen_board(&book), Some(7));
        let p = pending(&book).unwrap();
        assert_eq!(p.images, vec![moved]);
        assert_eq!(p.strokes.len(), 1);
    }

    #[test]
    fn an_image_moved_in_flight_stays_dirty_and_clear_wipes_both() {
        let mut book = Book::new();
        add_image(&mut book, 7, picture(1), FRAME);
        let sent = pending(&book).unwrap();
        let mut with_move = book.clone();
        update_image(
            &mut with_move,
            7,
            Arc::new(InkImage {
                x: 3.0,
                ..(*picture(1)).clone()
            }),
            FRAME,
        );
        mark_sent(&mut with_move, 7, &sent.strokes, &sent.images);
        assert_eq!(frozen_board(&with_move), Some(7));
        mark_sent(&mut book, 7, &sent.strokes, &sent.images);
        assert_eq!(frozen_board(&book), None);
        add_stroke(&mut book, 7, stroke(1.0), FRAME);
        clear_ink(&mut book, 7);
        assert_eq!(frozen_board(&book), None);
        assert!(board_ink(&book, 7).images.is_empty());
    }

    #[test]
    fn saved_state_round_trips_as_sent_ink_with_no_frame() {
        let a = stroke(1.0);
        let mut book = Book::new();
        add_stroke(&mut book, 7, a.clone(), FRAME);
        add_image(&mut book, 7, picture(1), FRAME);
        let p = pending(&book).unwrap();
        mark_sent(&mut book, 7, &p.strokes, &p.images);
        let raw = serialize(&board_ink(&book, 7));
        let restored = deserialize(&raw).unwrap();
        assert_eq!(restored.strokes, vec![a]);
        assert_eq!(restored.images, vec![picture(1)]);
        assert!(!restored.dirty);
        assert!(restored.frame.is_none());
        let mut fresh = Book::new();
        hydrate(&mut fresh, 9, restored);
        assert_eq!(frozen_board(&fresh), None);
        assert!(pending(&fresh).is_none());
    }

    #[test]
    fn serializes_to_the_webs_exact_wire_shape() {
        let mut ink = BoardInk::default();
        ink.strokes
            .push(Stroke::from(vec![Point { x: 1.5, y: 2.0 }]));
        ink.images.push(picture(3));
        ink.dirty = true;
        assert_eq!(
            serialize(&ink),
            json!({
                "v": 1,
                "strokes": [[{"x": 1.5, "y": 2.0}]],
                "images": [{"id": 3, "src": "data:image/png;base64,AAAA",
                            "x": 10.0, "y": 10.0, "width": 100.0, "height": 50.0}],
                "dirty": true,
            })
        );
    }

    #[test]
    fn restores_unsent_ink_as_unsent_and_adopts_the_layout_it_is_shown_in() {
        let mut book = Book::new();
        add_stroke(&mut book, 7, stroke(1.0), FRAME);
        let restored = deserialize(&serialize(&board_ink(&book, 7))).unwrap();
        let mut book = Book::new();
        hydrate(&mut book, 7, restored);
        assert!(ink_is_new(&board_ink(&book, 7)));
        assert_eq!(board_ink(&book, 7).frame, None);
        adopt_frame(&mut book, 7, LATER);
        assert_eq!(board_ink(&book, 7).frame, Some(LATER));
        adopt_frame(&mut book, 7, FRAME);
        assert_eq!(board_ink(&book, 7).frame, Some(LATER));
    }

    #[test]
    fn merges_saved_ink_under_edits_made_in_flight_and_ignores_junk() {
        let mut book = Book::new();
        add_stroke(&mut book, 7, stroke(1.0), FRAME);
        let saved = deserialize(&json!({
            "strokes": [[{"x": 5.0, "y": 1.0}, {"x": 6.0, "y": 2.0}]],
            "images": [{"id": 2, "src": "data:image/png;base64,AAAA",
                        "x": 10, "y": 10, "width": 100, "height": 50}],
            "dirty": false,
        }))
        .unwrap();
        hydrate(&mut book, 7, saved);
        let merged = board_ink(&book, 7);
        assert_eq!(merged.strokes.len(), 2);
        assert_eq!(merged.strokes[0][0].x, 5.0);
        assert_eq!(merged.strokes[1][0].x, 1.0);
        assert_eq!(merged.images.len(), 1);
        assert_eq!(merged.images[0].id, 2);
        assert!(merged.dirty);
        assert_eq!(merged.frame, Some(FRAME));
        assert!(deserialize(&Value::Null).is_none());
        assert!(deserialize(&json!({})).is_none());
        assert!(deserialize(&json!({"strokes": [], "images": [], "dirty": true})).is_none());
        assert!(deserialize(&json!({"strokes": [[{"x": "a"}]], "images": [{"id": 1}]})).is_none());
        assert!(
            deserialize(&json!({
                "strokes": [],
                "images": [{"id": 1, "src": "javascript:alert(1)",
                            "x": 0, "y": 0, "width": 1, "height": 1}],
            }))
            .is_none()
        );
    }

    #[test]
    fn hydrate_prefers_the_books_image_when_ids_collide() {
        let mut book = Book::new();
        add_image(&mut book, 7, picture(1), FRAME);
        let saved = BoardInk {
            images: vec![Arc::new(InkImage {
                x: 77.0,
                ..(*picture(1)).clone()
            })],
            ..BoardInk::default()
        };
        hydrate(&mut book, 7, saved);
        let images = board_ink(&book, 7).images;
        assert_eq!(images.len(), 1);
        assert_eq!(images[0].x, 10.0);
    }

    #[test]
    fn prune_drops_ink_on_boards_that_are_gone() {
        let mut book = Book::new();
        add_stroke(&mut book, 7, stroke(1.0), FRAME);
        add_stroke(&mut book, 8, stroke(2.0), FRAME);
        prune(&mut book, &[8]);
        assert_eq!(book.keys().copied().collect::<Vec<_>>(), vec![8]);
        prune(&mut book, &[8, 9]);
        assert_eq!(book.len(), 1);
        prune(&mut book, &[]);
        assert!(book.is_empty());
    }

    #[test]
    fn pending_walks_boards_in_ascending_order() {
        let mut book = Book::new();
        add_stroke(&mut book, 9, stroke(1.0), FRAME);
        add_stroke(&mut book, 3, stroke(1.0), FRAME);
        assert_eq!(pending(&book).unwrap().board_id, 3);
    }

    #[test]
    fn held_view_does_not_advance_to_a_pushed_board_while_one_is_frozen() {
        let view = whiteboard::view_for(&View::default(), &[board(1), board(2)]);
        assert_eq!(view.index, Some(1));
        let pushed = [board(1), board(2), board(3)];
        let held = held_view(&view, &pushed, Some(2));
        assert_eq!(held.index, Some(1));
        assert_eq!(held.seen, Some(2));
        let released = held_view(&held, &pushed, None);
        assert_eq!(
            released,
            View {
                index: Some(2),
                seen: Some(3)
            }
        );
    }

    #[test]
    fn held_view_follows_the_held_board_by_id_and_falls_back_when_it_is_gone() {
        let view = View {
            index: Some(1),
            seen: Some(2),
        };
        assert_eq!(
            held_view(&view, &[board(2), board(3)], Some(2)).index,
            Some(0)
        );
        let view = View {
            index: Some(0),
            seen: Some(1),
        };
        assert_eq!(
            held_view(&view, &[board(3)], Some(1)),
            View {
                index: Some(0),
                seen: Some(3)
            }
        );
        let view = View {
            index: Some(1),
            seen: Some(2),
        };
        assert_eq!(held_view(&view, &[board(1), board(2)], Some(2)), view);
    }

    #[test]
    fn captions_a_board_by_its_name_and_kind() {
        let mut b = board(4);
        b.kind = "html".into();
        b.title = Some("Mockup".into());
        assert_eq!(caption(&b), "Mockup · html");
    }

    #[test]
    fn frame_point_moves_content_into_the_frame_and_content_point_inverts_it() {
        let p = Point { x: 10.0, y: 150.0 };
        assert_eq!(frame_point(p, &FRAME), Point { x: 10.0, y: 30.0 });
        let zoomed = Frame { zoom: 2.0, ..FRAME };
        assert_eq!(frame_point(p, &zoomed), Point { x: 20.0, y: 180.0 });
        assert_eq!(content_point(frame_point(p, &zoomed), &zoomed), p);
    }

    #[test]
    fn next_image_id_is_past_the_largest() {
        assert_eq!(next_image_id(&[]), 1);
        assert_eq!(next_image_id(&[picture(1), picture(4)]), 5);
    }

    #[test]
    fn place_image_scales_down_centres_cascades_and_stays_inside() {
        let origin = Point { x: 0.0, y: 100.0 };
        let box_ = Size {
            width: 600.0,
            height: 400.0,
        };
        // 1000x500 fits in 360x240: scale 0.36.
        let p = place_image(
            Size {
                width: 1000.0,
                height: 500.0,
            },
            box_,
            0,
            origin,
        );
        assert_eq!((p.width, p.height), (360.0, 180.0));
        assert_eq!((p.x, p.y), (120.0, 210.0));
        // Never scaled up.
        let small = place_image(
            Size {
                width: 100.0,
                height: 50.0,
            },
            box_,
            1,
            origin,
        );
        assert_eq!((small.width, small.height), (100.0, 50.0));
        assert_eq!((small.x, small.y), (250.0 + 24.0, 100.0 + 175.0 + 24.0));
        // Cascade is clamped inside the box.
        let far = place_image(
            Size {
                width: 500.0,
                height: 300.0,
            },
            box_,
            7,
            origin,
        );
        assert!(far.x + far.width <= 600.0 && far.y + far.height <= 100.0 + 400.0);
    }

    #[test]
    fn move_image_keeps_a_grab_inside_the_bounds() {
        let image = (*picture(1)).clone();
        let bounds = Size {
            width: 600.0,
            height: 400.0,
        };
        let origin = Point { x: 0.0, y: 0.0 };
        assert_eq!(move_image(&image, 5.0, -3.0, bounds, origin).x, 15.0);
        assert_eq!(move_image(&image, 5.0, -3.0, bounds, origin).y, 7.0);
        assert_eq!(move_image(&image, -9999.0, 0.0, bounds, origin).x, -76.0);
        assert_eq!(move_image(&image, 9999.0, 9999.0, bounds, origin).x, 576.0);
        assert_eq!(move_image(&image, 9999.0, 9999.0, bounds, origin).y, 376.0);
    }

    #[test]
    fn resize_image_keeps_the_aspect_and_clamps() {
        let image = (*picture(1)).clone(); // 100x50, aspect 2
        let bounds = Size {
            width: 600.0,
            height: 400.0,
        };
        let r = resize_image(&image, 20.0, 10.0, bounds);
        assert_eq!((r.width, r.height), (120.0, 60.0));
        assert_eq!((r.x, r.y), (image.x, image.y));
        let tiny = resize_image(&image, -9999.0, -9999.0, bounds);
        assert_eq!((tiny.width, tiny.height), (64.0, 32.0));
        let huge = resize_image(&image, 99999.0, 99999.0, bounds);
        assert_eq!(huge.width, 3200.0);
    }

    // ---- the flatten ----

    fn decode(png: &[u8]) -> image::RgbaImage {
        image::load_from_memory_with_format(png, image::ImageFormat::Png)
            .unwrap()
            .to_rgba8()
    }

    fn encode(img: &image::RgbaImage) -> Vec<u8> {
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    const SMALL: Frame = Frame {
        width: 100.0,
        height: 60.0,
        scroll_left: 0.0,
        scroll_top: 0.0,
        zoom: 1.0,
    };

    fn caption_backdrop(text: &str) -> Backdrop {
        Backdrop::Caption { text: text.into() }
    }

    fn near(px: &image::Rgba<u8>, rgb: [u8; 3]) -> bool {
        (0..3).all(|i| (px[i] as i32 - rgb[i] as i32).abs() <= 12)
    }

    #[test]
    fn flattens_a_caption_and_a_stroke_at_twice_the_frame() {
        let line = Stroke::from(vec![Point { x: 10.0, y: 40.0 }, Point { x: 90.0, y: 40.0 }]);
        let png = flatten_png(&caption_backdrop("hello"), &[line], &[], &SMALL).unwrap();
        let img = decode(&png);
        assert_eq!(img.dimensions(), (200, 120));
        assert!(near(img.get_pixel(100, 80), [0xff, 0x2b, 0xd6]));
        // The strip, and the sheet under it.
        assert!(near(img.get_pixel(190, 4), [0x0e, 0x17, 0x22]));
        assert!(near(img.get_pixel(100, 110), [0x06, 0x0a, 0x10]));
    }

    #[test]
    fn flattens_a_one_point_stroke_as_a_dot() {
        let dot = Stroke::from(vec![Point { x: 50.0, y: 40.0 }]);
        let png = flatten_png(&caption_backdrop(""), &[dot], &[], &SMALL).unwrap();
        assert!(near(decode(&png).get_pixel(100, 80), [0xff, 0x2b, 0xd6]));
    }

    #[test]
    fn the_frame_maps_strokes_through_scroll_and_zoom() {
        let frame = Frame {
            scroll_top: 100.0,
            zoom: 2.0,
            ..SMALL
        };
        // Content (25, 70) lands at (50, 40) in the frame.
        let dot = Stroke::from(vec![Point { x: 25.0, y: 70.0 }]);
        let png = flatten_png(&caption_backdrop(""), &[dot], &[], &frame).unwrap();
        assert!(near(decode(&png).get_pixel(100, 80), [0xff, 0x2b, 0xd6]));
    }

    #[test]
    fn stretches_a_picture_backdrop_over_the_frame() {
        let mut tiny = image::RgbaImage::new(2, 2);
        for y in 0..2 {
            tiny.put_pixel(0, y, image::Rgba([255, 0, 0, 255]));
            tiny.put_pixel(1, y, image::Rgba([0, 0, 255, 255]));
        }
        let backdrop = Backdrop::Picture {
            png: Arc::new(encode(&tiny)),
        };
        let png = flatten_png(&backdrop, &[], &[], &SMALL).unwrap();
        let img = decode(&png);
        assert_eq!(img.dimensions(), (200, 120));
        let (l, r) = (img.get_pixel(10, 60), img.get_pixel(190, 60));
        assert!(l[0] > 200 && l[2] < 60, "left is red: {l:?}");
        assert!(r[2] > 200 && r[0] < 60, "right is blue: {r:?}");
    }

    #[test]
    fn draws_a_placed_image_under_the_strokes() {
        let mut green = image::RgbaImage::new(1, 1);
        green.put_pixel(0, 0, image::Rgba([0, 200, 0, 255]));
        let src = format!(
            "data:image/png;base64,{}",
            base64::Engine::encode(&base64::engine::general_purpose::STANDARD, encode(&green))
        );
        let pic = Arc::new(InkImage {
            id: 1,
            src,
            x: 10.0,
            y: 10.0,
            width: 20.0,
            height: 20.0,
        });
        let over = Stroke::from(vec![Point { x: 5.0, y: 20.0 }, Point { x: 35.0, y: 20.0 }]);
        let png = flatten_png(&caption_backdrop(""), &[over], &[pic], &SMALL).unwrap();
        let img = decode(&png);
        // Inside the box, off the stroke: green. On the stroke: ink.
        assert!(near(img.get_pixel(40, 30), [0, 200, 0]));
        assert!(near(img.get_pixel(40, 40), [0xff, 0x2b, 0xd6]));
    }

    #[test]
    fn escapes_the_caption_and_the_hrefs() {
        let svg = flatten_svg(
            &caption_backdrop("a & <b> \"q\""),
            &[],
            &[Arc::new(InkImage {
                src: "data:image/png;base64,\"><script/>".into(),
                ..(*picture(1)).clone()
            })],
            &SMALL,
        );
        assert!(svg.contains("a &amp; &lt;b&gt; &quot;q&quot;"));
        assert!(!svg.contains("<script/>"));
        // A hostile caption still renders.
        assert!(flatten_png(&caption_backdrop("a & <b> \"q\""), &[], &[], &SMALL).is_ok());
    }
}
