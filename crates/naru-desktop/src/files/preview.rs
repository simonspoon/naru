//! The Files tab's previews (task 2926): a file of a rendered type opens as
//! its preview, with the editor one toggle away (`file-preview-toggle`,
//! "Source" / "Preview", per path) when it is editable, as on the web:
//!
//! - markdown (`file-markdown`): gpui-component's `TextView`, its frontmatter
//!   split off and shown as text above (`frontmatter.ts`), relative images
//!   resolved beside the file and read through `core::files::safe_path`
//!   (`markdownAssets.ts`);
//! - an image (`file-image`, `fileImage.ts`'s allowlist, svg included): read
//!   through `core::files::read_file_download` and decoded off the UI thread,
//!   with zoom and pan (`imageZoom.ts`): the toolbar, Cmd/Ctrl-wheel about the
//!   pointer, wheel and drag to pan, double-click between fit and 100%;
//! - a csv / tsv (`file-csv`, `fileCsv.ts`): a table of the first
//!   [`MAX_CSV_ROWS`] rows;
//! - an html document (`file-web`, `fileHtml.ts`): in a web view (wry, the
//!   artifacts' `whiteboard::confined_factory`), the document inside an
//!   `<iframe sandbox srcdoc>` with an empty sandbox like the web's, the view
//!   confined to `about:blank` / `about:srcdoc`;
//! - audio and video (`file-media`, `fileMedia.ts`, task 2967): the same web
//!   view loads a page holding a `<video controls>` / `<audio controls>`
//!   whose source is serve's `files/raw` route, under a policy that allows
//!   media from that origin only; the element's `error` swaps in
//!   [`MEDIA_FAILED`].
//!
//! The previews show the editor's draft when there is one, so Preview shows
//! what Source holds. See `docs/desktop.md`, "Files (phase 9)".

use super::tabs::{self, PaneSide};
use super::{Doc, LABEL_CHARS, ProjectFiles, Root, View};
use crate::Main;
use crate::panels::tagged;
use crate::whiteboard::{Surface, SurfaceFactory};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Bounds, Context, ImageFormat, ImageSource, InteractiveElement, IntoElement,
    MouseButton, MouseDownEvent, MouseMoveEvent, ParentElement, Pixels, RenderImage, Role,
    ScrollEvent, SharedString, StatefulInteractiveElement, Styled, WeakEntity, Window, canvas, div,
    img, px, uniform_list,
};
use gpui_component::ActiveTheme;
use gpui_component::text::TextView;
use naru::core::FileContentView;
use naru::core::files::{read_file_download, safe_path};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};

// ---------------------------------------------------------------------------
// The ported rules.

/// The longest markdown file (in characters) that opens as its rendered
/// preview (`fileLimit.ts`'s `PREVIEW_MAX_CHARS`); past it, the editor.
pub const PREVIEW_MAX_CHARS: usize = 1024 * 1024;

/// Whether markdown of `chars` characters gets a rendered preview
/// (`previewsAt`).
pub fn previews_at(chars: usize) -> bool {
    chars <= PREVIEW_MAX_CHARS
}

/// How many data rows of a delimited file the table shows (the web's
/// `MAX_CSV_ROWS`).
pub const MAX_CSV_ROWS: usize = 1000;

/// What the player page says when the element cannot play the file (the
/// web's fallback line, `FileMediaBody`; its download link would navigate the
/// confined view, so the words stand alone).
pub const MEDIA_FAILED: &str = "This app cannot play this file.";

/// What an image the decoder refused says (the web's binary line).
pub const IMAGE_FAILED: &str = "Binary file — cannot display.";

/// The final extension of `path`'s last segment, lowercased: none for no dot
/// or a dotfile whose only dot leads the name.
fn extension(path: &str) -> Option<String> {
    let base = &path[path.rfind('/').map_or(0, |i| i + 1)..];
    match base.rfind('.') {
        Some(dot) if dot > 0 => Some(base[dot + 1..].to_ascii_lowercase()),
        _ => None,
    }
}

/// The MIME type an image path is shown as (`imageMimeForPath`, a mirror of
/// `core::files::image_mime`), or `None` when it is not an image.
pub fn image_mime_for_path(path: &str) -> Option<&'static str> {
    Some(match extension(path)?.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "ico" => "image/x-icon",
        "svg" => "image/svg+xml",
        _ => return None,
    })
}

/// Whether `path` renders as an image (`isImagePath`).
pub fn is_image_path(path: &str) -> bool {
    image_mime_for_path(path).is_some()
}

/// The decoder an image path takes.
fn image_format(path: &str) -> Option<ImageFormat> {
    Some(match image_mime_for_path(path)? {
        "image/png" => ImageFormat::Png,
        "image/jpeg" => ImageFormat::Jpeg,
        "image/gif" => ImageFormat::Gif,
        "image/webp" => ImageFormat::Webp,
        "image/bmp" => ImageFormat::Bmp,
        "image/x-icon" => ImageFormat::Ico,
        _ => ImageFormat::Svg,
    })
}

/// Whether `path` is an html document (`isHtmlDocumentPath`): `.html` /
/// `.htm` by extension, never the `html` language tag (`.vue` has it too).
pub fn is_html_document_path(path: &str) -> bool {
    matches!(extension(path).as_deref(), Some("html" | "htm"))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaKind {
    Video,
    Audio,
}

/// `fileMedia.ts`'s `mediaKindForPath` and `mediaMimeForPath` (a mirror of
/// `core::files::media_mime`).
pub fn media_for_path(path: &str) -> Option<(MediaKind, &'static str)> {
    use MediaKind::*;
    Some(match extension(path)?.as_str() {
        "mp4" | "m4v" => (Video, "video/mp4"),
        "mov" => (Video, "video/quicktime"),
        "webm" => (Video, "video/webm"),
        "m4a" => (Audio, "audio/mp4"),
        "mp3" => (Audio, "audio/mpeg"),
        "wav" => (Audio, "audio/wav"),
        "ogg" | "oga" => (Audio, "audio/ogg"),
        "aac" => (Audio, "audio/aac"),
        "flac" => (Audio, "audio/flac"),
        _ => return None,
    })
}

/// The field separator for a language tag (`delimiterFor`).
pub fn delimiter_for(language: Option<&str>) -> Option<char> {
    match language {
        Some("csv") => Some(','),
        Some("tsv") => Some('\t'),
        _ => None,
    }
}

/// A parsed delimited file (`DelimitedTable`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Table {
    pub header: Vec<String>,
    pub rows: Vec<Vec<String>>,
    /// Data records in the whole text, counted past `max_rows`.
    pub total: usize,
    pub truncated: bool,
}

/// `parseDelimited`: RFC4180-ish (a `"` opening a field quotes it, `""`
/// inside is a literal quote, a quoted field may hold the delimiter, CR or
/// LF; a `"` anywhere else is an ordinary character), one pass. `None` for no
/// records or a first record that is a single empty field.
pub fn parse_delimited(text: &str, delimiter: char, max_rows: usize) -> Option<Table> {
    let mut header: Option<Vec<String>> = None;
    let mut rows = Vec::new();
    let mut total = 0;
    let mut field = String::new();
    let mut record: Vec<String> = Vec::new();
    let (mut quoted, mut touched, mut started) = (false, false, false);
    let mut end_record = |record: &mut Vec<String>, field: &mut String| {
        record.push(std::mem::take(field));
        let done = std::mem::take(record);
        if header.is_none() {
            header = Some(done);
        } else {
            total += 1;
            if rows.len() < max_rows {
                rows.push(done);
            }
        }
    };
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if quoted {
            if ch == '"' {
                if chars.peek() == Some(&'"') {
                    field.push('"');
                    chars.next();
                } else {
                    quoted = false;
                }
            } else {
                field.push(ch);
            }
            continue;
        }
        if ch == '"' && !touched {
            quoted = true;
            touched = true;
            started = true;
        } else if ch == delimiter {
            record.push(std::mem::take(&mut field));
            touched = false;
            started = true;
        } else if ch == '\n' || ch == '\r' {
            if ch == '\r' && chars.peek() == Some(&'\n') {
                chars.next();
            }
            end_record(&mut record, &mut field);
            touched = false;
            started = false;
        } else {
            field.push(ch);
            touched = true;
            started = true;
        }
    }
    if started {
        end_record(&mut record, &mut field);
    }
    let header = header?;
    if header.len() == 1 && header[0].is_empty() {
        return None;
    }
    let truncated = total > rows.len();
    Some(Table {
        header,
        rows,
        total,
        truncated,
    })
}

/// The table's note, when it shows less than the file (the web's wording).
pub fn csv_note(table: &Table, file_truncated: bool) -> Option<String> {
    if file_truncated {
        Some(format!(
            "Showing the first {} rows; the file was truncated before it was read.",
            group(table.rows.len())
        ))
    } else if table.truncated {
        Some(format!(
            "Showing first {} of {} rows.",
            group(table.rows.len()),
            group(table.total)
        ))
    } else {
        None
    }
}

/// `n` with thousands separators (`toLocaleString` in an en locale).
fn group(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

static FRONTMATTER: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(r"\A---\r?\n((?s:.*?))\r?\n(?:---|\.\.\.)\r?\n?").expect("a valid pattern")
});

/// `splitFrontmatter`: a leading YAML block opening on the first line, and
/// the rest.
pub fn split_frontmatter(content: &str) -> (Option<&str>, &str) {
    match FRONTMATTER.captures(content) {
        Some(c) => {
            let whole = c.get(0).expect("the match");
            (
                Some(c.get(1).map_or("", |m| m.as_str())),
                &content[whole.end()..],
            )
        }
        None => (None, content),
    }
}

/// `resolveMarkdownImageSrc`: a markdown image's `src` as a path under the
/// root, or `None` when nothing may be fetched (an anchor, a remote or inline
/// source, a `..` out of the root, an escaped separator or dot segment).
/// `file_dir` is the markdown file's directory (`""` at the root).
pub fn resolve_markdown_image_src(file_dir: &str, src: &str) -> Option<String> {
    let raw = src.trim();
    if raw.is_empty() || raw.starts_with('#') || raw.starts_with("//") {
        return None;
    }
    if has_scheme(raw) {
        return None;
    }
    let path = &raw[..raw.find(['?', '#']).unwrap_or(raw.len())];
    if path.is_empty() {
        return None;
    }
    let mut out: Vec<String> = if path.starts_with('/') {
        Vec::new()
    } else {
        file_dir
            .split('/')
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect()
    };
    for segment in path.split('/') {
        match segment {
            "" | "." => continue,
            ".." => {
                out.pop()?;
            }
            _ => {
                let name = decode_segment(segment);
                if name == "." || name == ".." || name.contains('/') {
                    return None;
                }
                out.push(name);
            }
        }
    }
    (!out.is_empty()).then(|| out.join("/"))
}

/// `^[a-zA-Z][a-zA-Z0-9+.-]*:`.
fn has_scheme(s: &str) -> bool {
    let mut chars = s.chars();
    if !chars.next().is_some_and(|c| c.is_ascii_alphabetic()) {
        return false;
    }
    for c in chars {
        if c == ':' {
            return true;
        }
        if !(c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-')) {
            return false;
        }
    }
    false
}

/// One segment percent-decoded as UTF-8 (`decodeURIComponent`); a malformed
/// escape leaves the segment as it is.
fn decode_segment(segment: &str) -> String {
    let bytes = segment.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = segment.get(i + 1..i + 3);
            match hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                Some(b) if hex.is_some_and(|h| h.bytes().all(|c| c.is_ascii_hexdigit())) => {
                    out.push(b);
                    i += 3;
                }
                _ => return segment.to_string(),
            }
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| segment.to_string())
}

/// The document the web view loads for an html file: the file inside an
/// `<iframe sandbox srcdoc>` with an empty sandbox (no scripts, an opaque
/// origin, no top navigation; the web's `HtmlBody`), under a policy that
/// loads nothing from anywhere.
pub fn html_page(content: &str) -> String {
    let mut doc = String::with_capacity(content.len() + 512);
    doc.push_str(concat!(
        "<!doctype html><html><head><meta charset=\"utf-8\">",
        "<meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; ",
        "style-src 'unsafe-inline'; img-src data:; frame-src about:\">",
        "<style>html,body{margin:0;height:100%;background:#fff}",
        "iframe{border:0;width:100%;height:100%;display:block}</style>",
        "</head><body><iframe sandbox=\"\" title=\"Rendered HTML\" srcdoc=\""
    ));
    for c in content.chars() {
        match c {
            '&' => doc.push_str("&amp;"),
            '"' => doc.push_str("&quot;"),
            '<' => doc.push_str("&lt;"),
            '>' => doc.push_str("&gt;"),
            c => doc.push(c),
        }
    }
    doc.push_str("\"></iframe></body></html>");
    doc
}

/// `encodeURIComponent`: everything but `A-Za-z0-9 - _ . ! ~ * ' ( )` as
/// `%XX` per UTF-8 byte.
pub fn encode_component(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// The URL the player loads (`projectFileRawUrl`): serve's `files/raw`.
pub fn media_url(base: &str, project: i64, path: &str) -> String {
    format!(
        "{}/api/projects/{project}/files/raw?path={}",
        base.trim_end_matches('/'),
        encode_component(path)
    )
}

/// `base` as a bare `http(s)://host[:port]` origin to put in a policy, or
/// `None` when it holds anything else (a path, a quote, a `;`).
pub fn media_origin(base: &str) -> Option<String> {
    let base = base.trim_end_matches('/');
    let host = base
        .strip_prefix("http://")
        .or_else(|| base.strip_prefix("https://"))?;
    let ok = !host.is_empty()
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | ':' | '-' | '[' | ']'));
    ok.then(|| base.to_string())
}

fn escape_attr(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// The document the web view loads for a media file: the player with the
/// browser's controls and `preload="metadata"` (nothing plays until the
/// person presses play), under a policy that allows media from `origin`
/// alone and one inline script, by `nonce`, that shows [`MEDIA_FAILED`] when
/// the element errors. `None` when `base` is not a plain origin.
pub fn media_page(
    kind: MediaKind,
    base: &str,
    project: i64,
    path: &str,
    nonce: &str,
) -> Option<String> {
    let origin = media_origin(base)?;
    let src = escape_attr(&media_url(&origin, project, path));
    let tag = match kind {
        MediaKind::Video => "video",
        MediaKind::Audio => "audio",
    };
    Some(format!(
        concat!(
            "<!doctype html><html><head><meta charset=\"utf-8\">",
            "<meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; ",
            "media-src {origin}; style-src 'unsafe-inline'; script-src 'nonce-{nonce}'\">",
            "<style>html,body{{margin:0;height:100%;background:#fff;font:14px sans-serif;color:#666}}",
            "body{{display:flex;align-items:flex-start;justify-content:center;padding:12px;box-sizing:border-box}}",
            "video{{max-width:100%;max-height:100%}}audio{{width:100%}}[hidden]{{display:none}}",
            "</style></head><body>",
            "<{tag} id=\"m\" src=\"{src}\" controls preload=\"metadata\"></{tag}>",
            "<p id=\"f\" hidden>{failed}</p>",
            "<script nonce=\"{nonce}\">var m=document.getElementById('m');",
            "m.addEventListener('error',function(){{m.hidden=true;",
            "document.getElementById('f').hidden=false}});</script>",
            "</body></html>"
        ),
        origin = origin,
        nonce = nonce,
        tag = tag,
        src = src,
        failed = MEDIA_FAILED,
    ))
}

/// Where the html view may go: the page it was given and its frame.
pub fn navigation_allowed(_base: &str, url: &str) -> bool {
    url == "about:blank" || url == "about:srcdoc"
}

/// The html files' web view for the app (`main.rs`).
pub fn web_factory() -> SurfaceFactory {
    crate::whiteboard::confined_factory("", navigation_allowed)
}

/// Whether the html view shows: a pane has an html preview and no overlay (a
/// native view covers GPUI popovers) is open.
pub fn web_visible(has_target: bool, overlay: bool) -> bool {
    has_target && !overlay
}

// imageZoom.ts ------------------------------------------------------------

/// A size in points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Extent {
    pub w: f32,
    pub h: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

/// The scale (1 = one image pixel per point) and the image's top-left corner
/// from the stage's.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ZoomView {
    pub scale: f32,
    pub x: f32,
    pub y: f32,
}

pub const MAX_ZOOM: f32 = 32.;
pub const MIN_ZOOM: f32 = 0.1;
pub const ZOOM_STEP: f32 = 1.25;

fn usable(s: Extent) -> bool {
    s.w > 0. && s.h > 0. && s.w.is_finite() && s.h.is_finite()
}

/// The scale showing the whole image, never above 100%.
pub fn fit_scale(img: Extent, stage: Extent) -> f32 {
    if !usable(img) || !usable(stage) {
        return 1.;
    }
    1f32.min(stage.w / img.w).min(stage.h / img.h)
}

pub fn scale_bounds(img: Extent, stage: Extent) -> (f32, f32) {
    (MIN_ZOOM.min(fit_scale(img, stage)), MAX_ZOOM)
}

pub fn clamp_scale(scale: f32, img: Extent, stage: Extent) -> f32 {
    let (min, max) = scale_bounds(img, stage);
    if !scale.is_finite() {
        return min;
    }
    scale.clamp(min, max)
}

/// A smaller image is centred; a larger one may move only until its edge
/// meets the stage's.
fn clamp_axis(offset: f32, img: f32, stage: f32) -> f32 {
    if img <= stage {
        (stage - img) / 2.
    } else {
        offset.clamp(stage - img, 0.)
    }
}

pub fn clamp_view(view: ZoomView, img: Extent, stage: Extent) -> ZoomView {
    let scale = clamp_scale(view.scale, img, stage);
    ZoomView {
        scale,
        x: clamp_axis(view.x, img.w * scale, stage.w),
        y: clamp_axis(view.y, img.h * scale, stage.h),
    }
}

pub fn fit_view(img: Extent, stage: Extent) -> ZoomView {
    clamp_view(
        ZoomView {
            scale: fit_scale(img, stage),
            x: 0.,
            y: 0.,
        },
        img,
        stage,
    )
}

/// The view on screen for a stored one (`None` = fit).
pub fn resolve_view(view: Option<ZoomView>, img: Extent, stage: Extent) -> ZoomView {
    match view {
        None => fit_view(img, stage),
        Some(v) => clamp_view(v, img, stage),
    }
}

/// Zoom to `scale` keeping the image point under `at` where it is.
pub fn zoom_at(view: ZoomView, scale: f32, at: Point, img: Extent, stage: Extent) -> ZoomView {
    let next = clamp_scale(scale, img, stage);
    let k = next / view.scale;
    clamp_view(
        ZoomView {
            scale: next,
            x: at.x - (at.x - view.x) * k,
            y: at.y - (at.y - view.y) * k,
        },
        img,
        stage,
    )
}

pub fn pan_by(view: ZoomView, dx: f32, dy: f32, img: Extent, stage: Extent) -> ZoomView {
    clamp_view(
        ZoomView {
            scale: view.scale,
            x: view.x + dx,
            y: view.y + dy,
        },
        img,
        stage,
    )
}

/// The zoom factor of one Cmd/Ctrl-wheel delta in points (`wheelZoomFactor`
/// with `deltaMode` 0; a line delta comes in as 16 points each).
pub fn wheel_zoom_factor(delta_y: f32) -> f32 {
    (-delta_y.clamp(-25., 25.) * 0.01).exp()
}

/// The toolbar's next scale up (`up`) or down.
pub fn step_scale(scale: f32, up: bool) -> f32 {
    if up {
        scale * ZOOM_STEP
    } else {
        scale / ZOOM_STEP
    }
}

pub fn zoom_percent(scale: f32) -> String {
    format!("{}%", (scale * 100.).round() as i64)
}

pub fn is_fit(view: ZoomView, img: Extent, stage: Extent) -> bool {
    (view.scale - fit_scale(img, stage)).abs() < 1e-6
}

// ---------------------------------------------------------------------------
// What a document shows.

/// A file's rendered type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Image,
    Media(MediaKind),
    Markdown,
    Html,
    Csv(char),
}

/// The rendered type of `path` as read (the web's body order: image, media,
/// then nothing for a binary, markdown under the preview cap, an html
/// document, a delimited file).
pub fn kind_of(path: &str, view: &FileContentView) -> Option<Kind> {
    if is_image_path(path) {
        return Some(Kind::Image);
    }
    if let Some((media, _)) = media_for_path(path) {
        return Some(Kind::Media(media));
    }
    if view.is_binary {
        return None;
    }
    let lang = view.language.as_deref();
    if lang == Some("markdown")
        && (view.content.len() <= PREVIEW_MAX_CHARS || previews_at(view.content.chars().count()))
    {
        return Some(Kind::Markdown);
    }
    if is_html_document_path(path) {
        return Some(Kind::Html);
    }
    delimiter_for(lang).map(Kind::Csv)
}

/// A decoded image.
#[derive(Clone)]
pub(super) enum Picture {
    Loading,
    Ready(Arc<RenderImage>),
    Failed,
}

/// `(DocPreview::rev, the editor's edits)`.
type CacheKey = (u64, u64);

/// A document's preview state, kept beside its read (`Doc::preview`).
#[derive(Default)]
pub(super) struct DocPreview {
    /// Source is on: the editor shows instead of the preview.
    pub(super) source: bool,
    /// A fresh stamp (from [`REV`]) whenever the read is replaced: the
    /// caches' key, and the web view's, so a closed and reopened file never
    /// matches what it showed before.
    rev: u64,
    /// The text previewed, keyed by `(rev, editor edits)`.
    text: RefCell<Option<(CacheKey, SharedString)>>,
    /// The parsed table, same key.
    table: RefCell<Option<(CacheKey, Option<Rc<Table>>)>>,
    picture: Option<Picture>,
    /// The `rev` the last image load was started for: a newer read decodes
    /// again (the old picture stays up until the new one lands).
    requested: u64,
    /// Markdown image sources resolved through `safe_path`, once per read.
    images: Arc<Mutex<HashMap<String, Option<PathBuf>>>>,
    /// The stored zoom (`None` = fit).
    zoom: Option<ZoomView>,
    /// A drag's last pointer position.
    drag: Option<Point>,
    /// The image stage as last painted, per pane (`[focused, alt]`): the
    /// same file in both panes of a split has two.
    stage: [Rc<Cell<Bounds<Pixels>>>; 2],
}

/// Where `DocPreview::rev` stamps come from.
static REV: AtomicU64 = AtomicU64::new(0);

impl DocPreview {
    /// The read was replaced: the caches are stale.
    pub(super) fn replaced(&mut self) {
        self.rev = REV.fetch_add(1, Ordering::Relaxed) + 1;
        self.text.replace(None);
        self.table.replace(None);
        if let Ok(mut images) = self.images.lock() {
            images.clear();
        }
    }
}

/// The edits counter of `doc`'s editor, 0 without one.
fn edits(doc: &Doc) -> u64 {
    doc.editor.as_ref().map_or(0, |ed| ed.edits)
}

/// What `doc` previews: the editor's draft when it is in one, else the read.
fn text(doc: &Doc, cx: &App) -> SharedString {
    let key = (doc.preview.rev, edits(doc));
    if let Some((at, t)) = doc.preview.text.borrow().as_ref()
        && *at == key
    {
        return t.clone();
    }
    let t: SharedString = match (&doc.editor, &doc.view) {
        (Some(ed), _) => ed.state.read(cx).value().to_string().into(),
        (None, View::Text { view, .. }) => view.content.clone().into(),
        _ => SharedString::default(),
    };
    doc.preview.text.replace(Some((key, t.clone())));
    t
}

fn table(doc: &Doc, delimiter: char, cx: &App) -> Option<Rc<Table>> {
    let key = (doc.preview.rev, edits(doc));
    if let Some((at, t)) = doc.preview.table.borrow().as_ref()
        && *at == key
    {
        return t.clone();
    }
    let t = parse_delimited(&text(doc, cx), delimiter, MAX_CSV_ROWS).map(Rc::new);
    doc.preview.table.replace(Some((key, t.clone())));
    t
}

/// The preview `doc` shows now, if any: its kind when it is read, has one,
/// and is not in its editor (an editable file shows its editor for media,
/// and for anything while Source is on).
fn shown_kind(path: &str, doc: &Doc) -> Option<Kind> {
    let View::Text { view, .. } = &doc.view else {
        return None;
    };
    let kind = kind_of(path, view)?;
    if doc.editor.is_some() && (doc.preview.source || matches!(kind, Kind::Media(_))) {
        return None;
    }
    Some(kind)
}

/// Whether `kind` shows in the web view: an html document or a player.
fn is_web_kind(kind: Option<Kind>) -> bool {
    matches!(kind, Some(Kind::Html | Kind::Media(_)))
}

/// A nonce for one player page's script; the page is built here from escaped
/// parts, so it only has to differ per load.
fn nonce() -> String {
    static N: AtomicU64 = AtomicU64::new(0);
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    format!("{t:x}{:x}", N.fetch_add(1, Ordering::Relaxed))
}

/// The pane whose html or media preview the web view shows: the focused
/// pane's, else the other's.
fn web_side(p: &ProjectFiles) -> Option<PaneSide> {
    let html = |side| {
        let path = tabs::pane_of(&p.tabs, side)?.active.as_deref()?;
        let doc = p.docs.get(path)?;
        is_web_kind(shown_kind(path, doc)).then_some(())
    };
    let other = match p.tabs.focused {
        PaneSide::Left => PaneSide::Right,
        PaneSide::Right => PaneSide::Left,
    };
    [p.tabs.focused, other]
        .into_iter()
        .find(|&side| html(side).is_some())
}

/// What the Files tab holds for the html view.
#[derive(Default)]
pub struct Web {
    factory: Option<SurfaceFactory>,
    surface: Option<Box<dyn Surface>>,
    /// What the view was last given: project, path, read and edit counter.
    loaded: Option<(i64, String, u64, u64)>,
    visible: bool,
    error: Option<String>,
}

// ---------------------------------------------------------------------------
// The host.

impl Main {
    /// Turns the html files' web view on: `factory` makes it on the first
    /// render that needs one (`main.rs` passes [`web_factory`]); without one
    /// an html preview is an empty box.
    pub fn set_files_web(&mut self, factory: SurfaceFactory) {
        self.files.web.factory = Some(factory);
    }

    /// The rendered type the focused pane of `project` previews now.
    pub fn file_preview(&self, project: i64) -> Option<Kind> {
        let p = self.files.projects.get(&project)?;
        let path = p.active_path()?;
        shown_kind(path, p.docs.get(path)?)
    }

    /// Whether `path` of `project` shows its source (the toggle).
    pub fn file_source(&self, project: i64, path: &str) -> bool {
        self.files
            .projects
            .get(&project)
            .and_then(|p| p.docs.get(path))
            .is_some_and(|d| d.preview.source)
    }

    /// The image `path` of `project` shows, decoded: its size in pixels and
    /// the view on screen.
    pub fn file_image(&self, project: i64, path: &str) -> Option<(Extent, ZoomView)> {
        let doc = self.files.projects.get(&project)?.docs.get(path)?;
        let Some(Picture::Ready(image)) = &doc.preview.picture else {
            return None;
        };
        let img = extent_of(image);
        Some((
            img,
            resolve_view(doc.preview.zoom, img, stage_of(doc, false)),
        ))
    }

    /// Flips `path`'s Source / Preview toggle.
    fn toggle_source(&mut self, project: i64, path: &str, cx: &mut Context<Self>) {
        if let Some(doc) = self
            .files
            .projects
            .get_mut(&project)
            .and_then(|p| p.docs.get_mut(path))
        {
            doc.preview.source = !doc.preview.source;
            cx.notify();
        }
    }

    /// Reads and decodes image `path` of `project` off the UI thread, once
    /// per open (called when its read lands).
    pub(super) fn load_image(
        &mut self,
        project: i64,
        path: &str,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = self.files.projects.get_mut(&project) else {
            return;
        };
        let Root::Live(root) = p.root.clone() else {
            return;
        };
        let (Some(doc), Some(format)) = (p.docs.get_mut(path), image_format(path)) else {
            return;
        };
        let rev = doc.preview.rev;
        if doc.preview.picture.is_some() && doc.preview.requested == rev {
            return;
        }
        doc.preview.requested = rev;
        if doc.preview.picture.is_none() {
            doc.preview.picture = Some(Picture::Loading);
        }
        let svg = cx.svg_renderer();
        let decode = cx.background_executor().spawn({
            let (root, path) = (root.clone(), path.to_string());
            async move {
                let (_, bytes) = read_file_download(&root, &path).ok()?;
                gpui::Image::from_bytes(format, bytes)
                    .to_image_data(svg)
                    .ok()
            }
        });
        let path = path.to_string();
        cx.spawn_in(window, async move |this, cx| {
            let picture = match decode.await {
                Some(image) => Picture::Ready(image),
                None => Picture::Failed,
            };
            this.update(cx, |this, cx| {
                if let Some(p) = this.files.projects.get_mut(&project)
                    && p.root == Root::Live(root)
                    && let Some(doc) = p.docs.get_mut(&path)
                    && doc.preview.requested == rev
                {
                    doc.preview.picture = Some(picture);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// Applies `f` to `path`'s view on screen and keeps the answer.
    fn zoom(
        &mut self,
        project: i64,
        path: &str,
        alt: bool,
        f: impl FnOnce(ZoomView, Extent, Extent) -> Option<ZoomView>,
        cx: &mut Context<Self>,
    ) {
        let Some(doc) = self
            .files
            .projects
            .get_mut(&project)
            .and_then(|p| p.docs.get_mut(path))
        else {
            return;
        };
        let Some(Picture::Ready(image)) = &doc.preview.picture else {
            return;
        };
        let (img, stage) = (extent_of(image), stage_of(doc, alt));
        doc.preview.zoom = f(resolve_view(doc.preview.zoom, img, stage), img, stage);
        cx.notify();
    }

    /// Makes the html view when first needed, gives it the shown html file
    /// (its draft) and shows or hides it: hidden the moment the tab is left,
    /// no pane previews html, or an overlay (the switcher, the tab menu) is
    /// open. Called from `Main`'s render, which has the window.
    pub(crate) fn sync_files_web(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let target = self.files_project().and_then(|project| {
            let p = self.files.projects.get(&project)?;
            let side = web_side(p)?;
            let path = tabs::pane_of(&p.tabs, side)?.active.clone()?;
            let doc = p.docs.get(&path)?;
            let key = (project, path.clone(), doc.preview.rev, edits(doc));
            let page = match shown_kind(&path, doc) {
                Some(Kind::Media(kind)) => {
                    let base = self
                        .live
                        .serve
                        .as_ref()
                        .map_or_else(crate::serve::base_url, |s| s.base().to_string());
                    media_page(kind, &base, project, &path, &nonce())
                        .ok_or_else(|| format!("{base} is not a plain http origin"))
                }
                _ => Ok(html_page(&text(doc, cx))),
            };
            Some((key, page, p.menu.is_some()))
        });
        // A tab being dragged must reach the strips and the split edge under
        // the native view.
        let overlay =
            self.switcher.is_some() || cx.has_active_drag() || target.as_ref().is_some_and(|t| t.2);
        let want = web_visible(target.is_some(), overlay);
        let web = &mut self.files.web;
        if want
            && web.surface.is_none()
            && let Some(factory) = web.factory.clone()
        {
            match factory(window, cx) {
                Ok(surface) => web.surface = Some(surface),
                Err(why) => {
                    eprintln!("naru-desktop: files html view: {why}");
                    web.error = Some(format!("The page view is unavailable: {why}"));
                    web.factory = None;
                }
            }
        }
        let Some(surface) = web.surface.as_mut() else {
            return;
        };
        if want
            && let Some((key, page, _)) = target
            && web.loaded.as_ref() != Some(&key)
        {
            match page.and_then(|page| surface.load_html(&page, cx)) {
                Ok(()) => {
                    web.loaded = Some(key);
                    web.error = None;
                }
                Err(why) => web.error = Some(format!("The page could not load: {why}")),
            }
        }
        if web.visible != want {
            surface.set_visible(want, cx);
            web.visible = want;
        }
    }
}

fn extent_of(image: &RenderImage) -> Extent {
    let s = image.size(0);
    Extent {
        w: s.width.0 as f32,
        h: s.height.0 as f32,
    }
}

fn stage_of(doc: &Doc, alt: bool) -> Extent {
    let b = doc.preview.stage[alt as usize].get();
    Extent {
        w: f32::from(b.size.width),
        h: f32::from(b.size.height),
    }
}

// ---------------------------------------------------------------------------
// Painting.

/// `base`, suffixed for a pane that is not the focused one of a split (so
/// the same file in both panes has distinct ids).
fn id_of(base: &str, alt: bool) -> String {
    if alt {
        format!("{base}-alt")
    } else {
        base.to_string()
    }
}

/// `.files-edit-btn` / `.files-image-btn`: the shared button at .8rem.
fn small_button(id: String, text: &str, cx: &App) -> gpui::Stateful<gpui::Div> {
    crate::theme::button(tagged(id, text.to_string()), false, true, cx)
        .flex_none()
        .text_size(px(12.8))
        .cursor_pointer()
        .child(text.to_string())
}

/// The Source / Preview toggle over an editable file of a rendered type.
pub(super) fn toggle(
    main: &WeakEntity<Main>,
    project: i64,
    path: &str,
    doc: &Doc,
    alt: bool,
    cx: &App,
) -> Option<AnyElement> {
    let View::Text { view, .. } = &doc.view else {
        return None;
    };
    if doc.editor.is_none() || matches!(kind_of(path, view)?, Kind::Media(_)) {
        return None;
    }
    let text = if doc.preview.source {
        "Preview"
    } else {
        "Source"
    };
    let (main, path) = (main.clone(), path.to_string());
    Some(
        // The toggle's row sits in the header band: `--panel` over a hairline.
        div()
            .flex()
            .flex_none()
            .justify_end()
            .px(px(12.))
            .py(px(4.))
            .bg(crate::theme::palette(cx).panel)
            .border_b_1()
            .border_color(crate::theme::palette(cx).hairline)
            .child(
                small_button(id_of("file-preview-toggle", alt), text, cx).on_click(
                    move |_, _, cx| {
                        main.update(cx, |m, cx| m.toggle_source(project, &path, cx))
                            .ok();
                    },
                ),
            )
            .into_any_element(),
    )
}

/// `doc`'s preview, when it shows one (else the pane shows the editor or the
/// read-only view).
#[allow(clippy::too_many_arguments)]
fn render(
    main: &WeakEntity<Main>,
    project: i64,
    p: &ProjectFiles,
    side: PaneSide,
    path: &str,
    doc: &Doc,
    alt: bool,
    error: Option<&str>,
    surface: Option<AnyElement>,
    cx: &App,
) -> Option<AnyElement> {
    let kind = shown_kind(path, doc)?;
    let View::Text { view, .. } = &doc.view else {
        return None;
    };
    let theme = cx.theme();
    let (muted, border, danger) = (theme.muted_foreground, theme.border, theme.danger);
    let body = match kind {
        Kind::Markdown => markdown(p, path, doc, alt, cx),
        Kind::Csv(delimiter) => csv(path, view, table(doc, delimiter, cx)?, alt, cx),
        Kind::Image => image(main, project, path, doc, alt, cx),
        Kind::Html | Kind::Media(_) => {
            let here = web_side(p) == Some(side);
            let id = if kind == Kind::Html {
                "file-web"
            } else {
                "file-media"
            };
            tagged(id_of(id, alt), path.to_string())
                .role(Role::Group)
                .flex_1()
                .min_h(px(200.))
                .flex()
                .flex_col()
                .rounded(theme.radius)
                .border_1()
                .border_color(border)
                .when_some(error.filter(|_| here), |d, e| {
                    d.child(div().text_color(danger).child(e.to_string()))
                })
                .when(here, |d| d.children(surface))
                .when(!here, |d| {
                    d.child(
                        div()
                            .p_2()
                            .text_color(muted)
                            .child("The preview shows in the other pane."),
                    )
                })
                .into_any_element()
        }
    };
    Some(
        div()
            .flex_1()
            .min_w(px(0.))
            .min_h(px(0.))
            .flex()
            .flex_col()
            // `.files-content-header`: sans .85rem on `--panel` over a
            // hairline, the path in the language's accent.
            .child(
                tagged(id_of("file-view-path", alt), path.to_string())
                    .role(Role::Label)
                    .flex_none()
                    .px(px(12.))
                    .py(px(8.))
                    .bg(crate::theme::palette(cx).panel)
                    .border_b_1()
                    .border_color(crate::theme::palette(cx).hairline)
                    .text_size(crate::theme::tokens::TEXT_SM)
                    .text_color(super::syntax::accent_of_name(
                        path.rsplit('/').next().unwrap_or(path),
                        crate::theme::palette(cx),
                    ))
                    .child(path.to_string()),
            )
            .child(body)
            .into_any_element(),
    )
}

fn markdown(p: &ProjectFiles, path: &str, doc: &Doc, alt: bool, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let (muted, border) = (theme.muted_foreground, theme.border);
    let mono = theme.mono_font_family.clone();
    let all = text(doc, cx);
    let (front, body) = split_frontmatter(&all);
    let label = super::tree::head(body, LABEL_CHARS);
    let root = match &p.root {
        Root::Live(r) => r.clone(),
        _ => String::new(),
    };
    let dir = path[..path.rfind('/').unwrap_or(0)].to_string();
    // Each source is resolved (a `safe_path` canonicalize) once per read,
    // not on every paint; a miss is cached as refused too.
    let memo = doc.preview.images.clone();
    let resolve = move |uri: &gpui::SharedUri| {
        let key = uri.to_string();
        let cached = memo.lock().ok().and_then(|m| m.get(&key).cloned());
        let found = cached.unwrap_or_else(|| {
            let found = resolve_markdown_image_src(&dir, &key)
                .and_then(|rel| safe_path(&root, &rel))
                .filter(|abs| abs.is_file());
            if let Ok(mut m) = memo.lock() {
                m.insert(key, found.clone());
            }
            found
        });
        ImageSource::from(found.unwrap_or_default())
    };
    let id = id_of("file-markdown", alt);
    tagged(id.clone(), label)
        .role(Role::Group)
        .id(SharedString::from(format!("{id}-scroll")))
        .flex_1()
        .min_h(px(0.))
        .overflow_y_scroll()
        .p_2()
        .when_some(front, |d, front| {
            d.child(
                tagged(id_of("file-frontmatter", alt), front.to_string())
                    .role(Role::Group)
                    .mb_2()
                    .p_2()
                    .rounded(theme.radius)
                    .border_1()
                    .border_color(border)
                    .child(div().text_color(muted).text_sm().child("Frontmatter"))
                    .child(
                        div()
                            .font_family(mono)
                            .text_sm()
                            .whitespace_normal()
                            .child(front.to_string()),
                    ),
            )
        })
        .child(
            TextView::markdown(
                SharedString::from(format!("{id}-body-{path}")),
                SharedString::from(body.to_string()),
            )
            .selectable(true)
            // `code`: mono on `--panel-raised` (index.css:207), not the
            // library's accent fill.
            .inline_code_style(
                gpui::StyleRefinement::default()
                    .bg(crate::theme::palette(cx).panel_raised)
                    .text_color(crate::theme::palette(cx).text)
                    .font_family(crate::theme::tokens::FONT_MONO),
            )
            .image_source(resolve),
        )
        .into_any_element()
}

const CELL_H: f32 = 24.;

/// A column's width: its widest cell among the header and the first rows,
/// within bounds.
fn column_widths(table: &Table) -> Vec<f32> {
    (0..table.header.len())
        .map(|c| {
            let chars = std::iter::once(&table.header)
                .chain(table.rows.iter().take(200))
                .filter_map(|r| r.get(c))
                .map(|s| s.chars().count())
                .max()
                .unwrap_or(0);
            (chars as f32 * 9. + 24.).clamp(60., 320.)
        })
        .collect()
}

fn csv(path: &str, view: &FileContentView, table: Rc<Table>, alt: bool, cx: &App) -> AnyElement {
    let theme = cx.theme();
    // `.files-content-csv`: mono .8rem, cells .15rem .6rem on a `--border` grid,
    // the header on `--panel`.
    let (muted, border, head_bg) = (
        theme.muted_foreground,
        crate::theme::palette(cx).border,
        crate::theme::palette(cx).panel,
    );
    let widths = Rc::new(column_widths(&table));
    let total_w: f32 = widths.iter().sum();
    let note = csv_note(&table, view.truncated);
    let label = format!(
        "{path}: {} columns, {} rows",
        table.header.len(),
        table.rows.len()
    );
    let cell = |text: String, w: f32| {
        div()
            .w(px(w))
            .flex_none()
            .h(px(CELL_H))
            .px(px(9.6))
            .flex()
            .items_center()
            .border_r_1()
            .border_color(border)
            .overflow_hidden()
            .whitespace_nowrap()
            .child(text)
    };
    let header = div()
        .flex()
        .flex_none()
        .bg(head_bg)
        .border_b_1()
        .border_color(border)
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .font_family(crate::theme::tokens::FONT_MONO)
        .text_size(px(12.8))
        .children(
            table
                .header
                .iter()
                .zip(widths.iter())
                .map(|(t, w)| cell(t.clone(), *w)),
        );
    let rows = {
        let (table, widths) = (table.clone(), widths.clone());
        uniform_list(
            SharedString::from(id_of("file-csv-rows", alt)),
            table.rows.len(),
            move |range, _, _| {
                range
                    .map(|r| {
                        let row = &table.rows[r];
                        div()
                            .flex()
                            .border_b_1()
                            .border_color(border)
                            .font_family(crate::theme::tokens::FONT_MONO)
                            .text_size(px(12.8))
                            .children(widths.iter().enumerate().map(|(c, w)| {
                                div()
                                    .w(px(*w))
                                    .flex_none()
                                    .h(px(CELL_H))
                                    .px(px(9.6))
                                    .flex()
                                    .items_center()
                                    .border_r_1()
                                    .border_color(border)
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .child(row.get(c).cloned().unwrap_or_default())
                            }))
                    })
                    .collect::<Vec<_>>()
            },
        )
        .flex_1()
    };
    tagged(id_of("file-csv", alt), label)
        .role(Role::Group)
        .flex_1()
        .min_h(px(0.))
        .flex()
        .flex_col()
        .child(
            div()
                .id(SharedString::from(id_of("file-csv-scroll", alt)))
                .flex_1()
                .min_h(px(0.))
                .overflow_x_scroll()
                .rounded(theme.radius)
                .border_1()
                .border_color(border)
                .child(
                    div()
                        .w(px(total_w))
                        .h_full()
                        .flex()
                        .flex_col()
                        .child(header)
                        .child(rows),
                ),
        )
        .when_some(note, |d, note| {
            d.child(
                tagged(id_of("file-csv-note", alt), note.clone())
                    .role(Role::Label)
                    .text_color(muted)
                    .child(note),
            )
        })
        .into_any_element()
}

fn image(
    main: &WeakEntity<Main>,
    project: i64,
    path: &str,
    doc: &Doc,
    alt: bool,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let (muted, border) = (theme.muted_foreground, theme.border);
    let image = match &doc.preview.picture {
        Some(Picture::Ready(image)) => image.clone(),
        Some(Picture::Failed) => {
            return tagged(id_of("file-image-failed", alt), IMAGE_FAILED)
                .role(Role::Label)
                .text_color(muted)
                .child(IMAGE_FAILED)
                .into_any_element();
        }
        _ => {
            return div().text_color(muted).child("Loading…").into_any_element();
        }
    };
    let img_size = extent_of(&image);
    let stage = doc.preview.stage[alt as usize].clone();
    let view = resolve_view(doc.preview.zoom, img_size, stage_of(doc, alt));
    let percent = zoom_percent(view.scale);
    let path_s = path.to_string();
    // A handler that applies `f` to this image's view.
    let act = |f: Rc<dyn Fn(ZoomView, Extent, Extent) -> Option<ZoomView>>| {
        let (main, path) = (main.clone(), path_s.clone());
        move |cx: &mut App| {
            let f = f.clone();
            main.update(cx, |m, cx| {
                m.zoom(project, &path, alt, move |v, i, s| f(v, i, s), cx)
            })
            .ok();
        }
    };
    let centre = |s: Extent| Point {
        x: s.w / 2.,
        y: s.h / 2.,
    };
    let zoom_out = act(Rc::new(move |v, i, s| {
        Some(zoom_at(v, step_scale(v.scale, false), centre(s), i, s))
    }));
    let zoom_in = act(Rc::new(move |v, i, s| {
        Some(zoom_at(v, step_scale(v.scale, true), centre(s), i, s))
    }));
    let fit = act(Rc::new(|_, _, _| None));
    let actual = act(Rc::new(move |v, i, s| {
        Some(zoom_at(v, 1., centre(s), i, s))
    }));
    let bar = div()
        .flex()
        .flex_none()
        .items_center()
        .gap_1()
        .child(
            small_button(id_of("file-image-zoom-out", alt), "−", cx)
                .on_click(move |_, _, cx| zoom_out(cx)),
        )
        .child(
            tagged(id_of("file-image-zoom", alt), percent.clone())
                .role(Role::Label)
                .w(px(52.))
                .flex()
                .justify_center()
                .child(percent.clone()),
        )
        .child(
            small_button(id_of("file-image-zoom-in", alt), "+", cx)
                .on_click(move |_, _, cx| zoom_in(cx)),
        )
        .child(
            small_button(id_of("file-image-fit", alt), "Fit", cx).on_click(move |_, _, cx| fit(cx)),
        )
        .child(
            small_button(id_of("file-image-actual", alt), "100%", cx)
                .on_click(move |_, _, cx| actual(cx)),
        )
        .child(
            div()
                .text_color(muted)
                .text_sm()
                .child(format!("{} × {}", img_size.w as i64, img_size.h as i64)),
        );
    let origin = {
        let stage = stage.clone();
        move |p: gpui::Point<Pixels>| {
            let b = stage.get();
            Point {
                x: f32::from(p.x - b.origin.x),
                y: f32::from(p.y - b.origin.y),
            }
        }
    };
    let (wheel, down, mv, up) = (main.clone(), main.clone(), main.clone(), main.clone());
    let (wp, dp, mp, upp) = (
        path_s.clone(),
        path_s.clone(),
        path_s.clone(),
        path_s.clone(),
    );
    let (o1, o2, o3) = (origin.clone(), origin.clone(), origin);
    let label = format!(
        "{path} {} × {} at {percent}",
        img_size.w as i64, img_size.h as i64
    );
    let area = stage.clone();
    let stage_el = tagged(id_of("file-image", alt), label)
        .role(Role::Image)
        .flex_1()
        .min_h(px(0.))
        .relative()
        .overflow_hidden()
        .rounded(theme.radius)
        .border_1()
        .border_color(border)
        .cursor_grab()
        .on_scroll(move |e: &ScrollEvent, window, cx| {
            let delta = e.delta.pixel_delta(window.line_height());
            let (dx, dy) = (f32::from(delta.x), f32::from(delta.y));
            let at = o1(e.position);
            let zoom = e.modifiers.platform || e.modifiers.control;
            wheel
                .update(cx, |m, cx| {
                    m.zoom(
                        project,
                        &wp,
                        alt,
                        |v, i, s| {
                            Some(if zoom {
                                zoom_at(v, v.scale * wheel_zoom_factor(-dy), at, i, s)
                            } else {
                                pan_by(v, dx, dy, i, s)
                            })
                        },
                        cx,
                    )
                })
                .ok();
        })
        .on_mouse_down(MouseButton::Left, move |e: &MouseDownEvent, _, cx| {
            let (at, clicks) = (o2(e.position), e.click_count);
            down.update(cx, |m, cx| {
                if clicks >= 2 {
                    m.zoom(
                        project,
                        &dp,
                        alt,
                        |v, i, s| is_fit(v, i, s).then(|| zoom_at(v, 1., at, i, s)),
                        cx,
                    );
                } else if let Some(doc) = m
                    .files
                    .projects
                    .get_mut(&project)
                    .and_then(|p| p.docs.get_mut(&dp))
                {
                    doc.preview.drag = Some(at);
                }
            })
            .ok();
        })
        .on_mouse_move(move |e: &MouseMoveEvent, _, cx| {
            let at = o3(e.position);
            let pressed = e.pressed_button == Some(MouseButton::Left);
            mv.update(cx, |m, cx| {
                let Some(doc) = m
                    .files
                    .projects
                    .get_mut(&project)
                    .and_then(|p| p.docs.get_mut(&mp))
                else {
                    return;
                };
                let Some(from) = doc.preview.drag else { return };
                if !pressed {
                    doc.preview.drag = None;
                    return;
                }
                doc.preview.drag = Some(at);
                m.zoom(
                    project,
                    &mp,
                    alt,
                    |v, i, s| Some(pan_by(v, at.x - from.x, at.y - from.y, i, s)),
                    cx,
                );
            })
            .ok();
        })
        .on_mouse_up(MouseButton::Left, move |_, _, cx| {
            up.update(cx, |m, _| {
                if let Some(doc) = m
                    .files
                    .projects
                    .get_mut(&project)
                    .and_then(|p| p.docs.get_mut(&upp))
                {
                    doc.preview.drag = None;
                }
            })
            .ok();
        })
        .child(
            canvas(
                move |bounds, window, _| {
                    if area.get() != bounds {
                        area.set(bounds);
                        window.refresh();
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .size_full(),
        )
        .child(
            img(ImageSource::Render(image))
                .absolute()
                .left(px(view.x))
                .top(px(view.y))
                .w(px(img_size.w * view.scale))
                .h(px(img_size.h * view.scale)),
        );
    div()
        .flex_1()
        .min_h(px(0.))
        .flex()
        .flex_col()
        .gap_1()
        .child(bar)
        .child(stage_el)
        .into_any_element()
}

/// The pane's preview or `None`, with the pieces the pane already holds.
pub(super) fn pane_body(
    main: &WeakEntity<Main>,
    state: &Main,
    project: i64,
    p: &ProjectFiles,
    side: PaneSide,
    path: &str,
    cx: &App,
) -> Option<AnyElement> {
    let doc = p.docs.get(path)?;
    let split = p.tabs.right.is_some();
    let alt = split && p.tabs.focused != side;
    let web = &state.files.web;
    render(
        main,
        project,
        p,
        side,
        path,
        doc,
        alt,
        web.error.as_deref(),
        web.surface.as_ref().and_then(|s| s.element()),
        cx,
    )
}
