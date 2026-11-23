//! The Chat panel's behaviour (task 2987), a port of the web chat in
//! `LiveHub.tsx` and its pure rules (`liveScroll.ts`, `liveComposerReveal.ts`,
//! `liveDraftMode.ts`, `livePastedImage.ts`):
//!
//! - **Scroll**: the transcript scrolls (wheel, trackpad, PageUp/PageDown,
//!   Home/End, Up/Down while it has focus) and follows new turns only while
//!   within [`NEAR_BOTTOM_PX`] of the bottom; the person's own new turn always
//!   brings it back; scrolled away, a "Jump to latest" pill counts what
//!   arrived since.
//! - **Composer**: shown while the pointer is in the bottom [`REVEAL_ZONE`] of
//!   the chat (or over the composer itself), while the input has focus, and
//!   while it holds a draft or a staged picture; it folds away
//!   [`HIDE_DELAY`] after the pointer leaves.
//! - **Auto / Draft**: Auto posts each heard utterance; Draft appends it to the
//!   box and a closing "send it" sends the whole box. Remembered in the layout
//!   file (`liveAutoSend`, absent = Auto).
//! - **Devices**: the microphone and speaker the audio link opens, remembered
//!   in the layout file (`liveInputDevice`, `liveOutputDevice`; absent =
//!   Default). The debug-build rule (only `BlackHole 2ch`) is enforced in
//!   `devices::choose_named`.
//! - **Picture**: pasted (⌘V into the focused input), picked (the paperclip's
//!   open panel) or dropped on the panel; a picture is converted to PNG and
//!   staged as a chip, and rides on the next turn as `image: {png_base64}`
//!   (`media_for_turn`: it wins over pending board ink). Any other dropped or
//!   picked file adds its absolute path to the draft.

use super::{Live, Turn};
use crate::Main;
use crate::devices::{self, Choice};
use crate::icons::Glyph;
use crate::inbox::{button, icon_button};
use crate::panels::{tagged, tip};
use crate::theme::{self, tokens};
use base64::Engine as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Bounds, ClipboardEntry, ClipboardItem, Context, ExternalPaths, FocusHandle,
    InteractiveElement, IntoElement, KeyDownEvent, MouseButton, ParentElement, PathPromptOptions,
    Pixels, Role, ScrollHandle, StatefulInteractiveElement, Styled, Task, WeakEntity, Window,
    canvas, div, img, point, px,
};
use gpui_component::input::{Input, Paste};
use regex::Regex;
use serde_json::{Value, json};
use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

/// How close to the bottom still counts as "at the bottom" (the web's
/// `NEAR_BOTTOM_PX`).
pub const NEAR_BOTTOM_PX: f32 = 48.0;

/// How tall the hover strip at the chat's bottom edge is while the composer is
/// hidden.
pub const REVEAL_ZONE: f32 = 72.0;

/// How long after the pointer leaves before the composer folds away.
pub const HIDE_DELAY: Duration = Duration::from_millis(1000);

/// The layout-file keys (in `panels`).
pub const AUTO_SEND_KEY: &str = "liveAutoSend";
pub const INPUT_DEVICE_KEY: &str = "liveInputDevice";
pub const OUTPUT_DEVICE_KEY: &str = "liveOutputDevice";

/// What a failed conversion says for bytes that are not a picture.
pub const NOT_A_PICTURE: &str = "not a picture this app can read";

// ---- pure rules ---------------------------------------------------------

/// True when the reader is at, or within [`NEAR_BOTTOM_PX`] of, the end.
pub fn is_near_bottom(scroll_top: f32, scroll_height: f32, client_height: f32) -> bool {
    scroll_height - scroll_top - client_height <= NEAR_BOTTOM_PX
}

/// Turns that arrived since the reader scrolled away (`away_at` = the turn
/// count at that moment); 0 when they never left or the list shrank.
pub fn new_since(turn_count: usize, away_at: Option<usize>) -> usize {
    away_at.map_or(0, |at| turn_count.saturating_sub(at))
}

/// True when `turns` holds one of the person's own turns newer than `seen_id`
/// (the highest id the transcript had already shown): their own message,
/// typed or spoken, always brings the transcript back to the bottom.
pub fn own_turn_since(turns: &[Turn], seen_id: i64) -> bool {
    turns.iter().any(|t| t.role == "user" && t.id > seen_id)
}

/// Whether the composer is shown.
pub fn composer_shown(hovered: bool, focused: bool, draft: &str, staged: bool) -> bool {
    hovered || focused || !draft.is_empty() || staged
}

/// Whether a pointer at `y` is in the reveal zone: the bottom [`REVEAL_ZONE`]
/// of the chat or, while the box is shown, anywhere over it.
pub fn in_reveal_zone(y: f32, bottom: f32, composer_top: Option<f32>) -> bool {
    if y > bottom {
        return false;
    }
    let top = (bottom - REVEAL_ZONE).min(composer_top.unwrap_or(f32::INFINITY));
    y >= top
}

fn send_it() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?iu)(^|[^\p{L}\p{N}])send[^\p{L}\p{N}]+it[^\p{L}\p{N}]*$").unwrap()
    })
}

/// The utterance without a closing "send it", or `None` when it does not end
/// with one (`stripSendIt`): "the fix, send it" gives "the fix".
pub fn strip_send_it(heard: &str) -> Option<String> {
    let lead = send_it().captures(heard)?.get(1)?;
    let kept = &heard[..lead.end()];
    Some(
        kept.trim_end_matches(|c: char| c.is_whitespace() || ",;:–—-".contains(c))
            .to_string(),
    )
}

/// A heard piece added to the end of the draft, one space between them.
pub fn append_heard(draft: &str, heard: &str) -> String {
    let piece = heard.trim();
    if piece.is_empty() {
        return draft.to_string();
    }
    if draft.trim().is_empty() {
        return piece.to_string();
    }
    if draft.ends_with(char::is_whitespace) {
        format!("{draft}{piece}")
    } else {
        format!("{draft} {piece}")
    }
}

/// One heard utterance landing in draft mode: the box's new text and whether
/// the person asked for it to be sent. Every utterance lands, however short.
pub fn draft_turn(draft: &str, heard: &str) -> (String, bool) {
    match strip_send_it(heard) {
        None => (append_heard(draft, heard), false),
        Some(rest) => (append_heard(draft, &rest), true),
    }
}

/// Which picture a turn about to post carries when both are pending: the
/// pasted image wins and the ink stays pending (the server takes one).
#[derive(Debug, PartialEq, Eq)]
pub enum Media {
    Image,
    Ink,
    None,
}

pub fn media_for_turn(has_image: bool, has_ink: bool) -> Media {
    match (has_image, has_ink) {
        (true, _) => Media::Image,
        (false, true) => Media::Ink,
        _ => Media::None,
    }
}

/// `bytes` as a PNG serve will take: a PNG is kept, a TIFF (what the clipboard
/// offers) is re-encoded, anything else is [`NOT_A_PICTURE`]; over serve's cap
/// (`LIVE_INK_MAX`) is an error saying so.
pub fn to_png(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let png = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        bytes.to_vec()
    } else {
        let decoded = image::load_from_memory(bytes).map_err(|_| NOT_A_PICTURE.to_string())?;
        let mut out = std::io::Cursor::new(Vec::new());
        decoded
            .write_to(&mut out, image::ImageFormat::Png)
            .map_err(|e| format!("the picture could not be converted: {e}"))?;
        out.into_inner()
    };
    let max = naru::core::LIVE_INK_MAX;
    if png.len() > max {
        return Err(format!(
            "that picture is {:.1} MB as a PNG and serve takes at most {} MB",
            png.len() as f64 / 1_048_576.0,
            max / 1_048_576
        ));
    }
    Ok(png)
}

/// What a device button and the hint line say for a pick: its name, or for
/// Default the system default (a debug build's is the one device it opens).
pub fn shown_name(debug: bool, chosen: Option<&str>) -> String {
    match (chosen, debug) {
        (Some(name), _) => name.to_string(),
        (None, true) => format!("{} (debug build)", devices::DEBUG_DEVICE),
        (None, false) => "system default".to_string(),
    }
}

/// A picked or dropped file, sniffed.
enum Picked {
    Png(Vec<u8>),
    /// Not a picture (or too big to read): its path goes in the draft.
    File(String),
    Failed(String),
}

/// How much of a file is read to tell a picture from anything else.
const SNIFF: usize = 32;
/// Files over this are never read (a PNG over `LIVE_INK_MAX` is refused anyway,
/// and a raw TIFF is not much bigger).
const READ_MAX: u64 = 64 * 1024 * 1024;

fn read_picked(path: PathBuf) -> Picked {
    use std::io::Read as _;
    let shown = path.display().to_string();
    let mut file = match std::fs::File::open(&path) {
        Ok(f) => f,
        Err(e) => return Picked::Failed(format!("{shown}: {e}")),
    };
    let len = file.metadata().map_or(0, |m| m.len());
    let mut head = Vec::new();
    if file
        .by_ref()
        .take(SNIFF as u64)
        .read_to_end(&mut head)
        .is_err()
        || len > READ_MAX
        || image::guess_format(&head).is_err()
    {
        return Picked::File(shown);
    }
    let mut bytes = head;
    if let Err(e) = file.read_to_end(&mut bytes) {
        return Picked::Failed(format!("{shown}: {e}"));
    }
    match to_png(&bytes) {
        Ok(png) => Picked::Png(png),
        Err(e) if e == NOT_A_PICTURE => Picked::File(shown),
        Err(e) => Picked::Failed(e),
    }
}

// ---- state ----------------------------------------------------------------

/// Which device list the open menu shows.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Input,
    Output,
}

impl Kind {
    fn id(self) -> &'static str {
        match self {
            Kind::Input => "input",
            Kind::Output => "output",
        }
    }
}

/// A picture waiting for the next turn.
pub(super) struct Staged {
    png_base64: String,
    image: Arc<gpui::Image>,
    size: (f32, f32),
}

pub(super) struct Chat {
    /// The transcript sticks to the bottom (a `Cell`: the render settles it).
    following: Cell<bool>,
    /// The turn count when the reader scrolled away.
    away_at: Cell<Option<usize>>,
    /// The highest turn id the transcript has held.
    seen_id: Cell<i64>,
    /// Whether the composer took room in the last frame.
    was_shown: Cell<bool>,
    /// The scroller's furthest offset when last settled: it moves when the
    /// content grows (a caption revealing its words) or the scroller resizes
    /// (the error line), never when the reader scrolls.
    max_y: Cell<f32>,
    /// A scroll to the end is waiting for its paint (which clears this), so a
    /// settle before then must not read the stale position as "scrolled away".
    pinned: Rc<Cell<bool>>,
    /// The transcript's focus (the keys scroll it only while it has focus).
    pub(super) focus: FocusHandle,
    /// The chat body's and the composer's bounds, from the last layout.
    body: Rc<Cell<Option<Bounds<Pixels>>>>,
    composer: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// The pointer is in the reveal zone; the hide delay is running.
    zone: bool,
    grace: bool,
    /// The input has focus.
    focused: bool,
    hide: Option<Task<()>>,
    staged: Option<Staged>,
    menu: Option<Kind>,
    names: (Vec<String>, Vec<String>),
}

impl Chat {
    pub(super) fn new(cx: &mut App) -> Chat {
        Chat {
            following: Cell::new(true),
            away_at: Cell::new(None),
            seen_id: Cell::new(0),
            was_shown: Cell::new(false),
            max_y: Cell::new(0.),
            pinned: Rc::new(Cell::new(false)),
            focus: cx.focus_handle(),
            body: Rc::new(Cell::new(None)),
            composer: Rc::new(Cell::new(None)),
            zone: false,
            grace: false,
            focused: false,
            hide: None,
            staged: None,
            menu: None,
            names: (Vec::new(), Vec::new()),
        }
    }

    /// Asks for the end at the next paint.
    fn scroll_end(&self, scroll: &ScrollHandle) {
        self.pinned.set(true);
        scroll.scroll_to_bottom();
    }

    /// Back to the start (a new session).
    pub(super) fn reset(&self) {
        self.following.set(true);
        self.away_at.set(None);
        self.seen_id.set(0);
    }

    /// New turns merged: the person's own new turn (or any while at the
    /// bottom) keeps the transcript pinned to the end. `turns` is the whole list.
    pub(super) fn merged(&self, turns: &[Turn], scroll: &ScrollHandle) {
        let seen = self.seen_id.get();
        if own_turn_since(turns, seen) {
            self.following.set(true);
            self.away_at.set(None);
        }
        if let Some(last) = turns.last() {
            self.seen_id.set(seen.max(last.id));
        }
        if self.following.get() {
            self.scroll_end(scroll);
        }
    }

    /// Keeps the end in view while following (a picture arrived and grew a bubble).
    pub(super) fn pin(&self, scroll: &ScrollHandle) {
        if self.following.get() {
            self.scroll_end(scroll);
        }
    }

    /// Settles follow from where the reader is (called while drawing): leaving
    /// the bottom stops following and remembers the turn count; coming back
    /// resumes. A composer that appeared or folded away, content that grew
    /// or a scroller that resized moved the end, so while following the end
    /// stays pinned (the web's ResizeObserver and caption follow).
    fn settle(&self, scroll: &ScrollHandle, turns: usize, shown: bool) {
        let max_y = f32::from(scroll.max_offset().y);
        let old_max = self.max_y.replace(max_y);
        // A scroll to the end is waiting for its paint: the position read now
        // is the old one, so it says nothing.
        if self.pinned.get() {
            self.was_shown.set(shown);
            return;
        }
        let composer = self.was_shown.replace(shown) != shown;
        // The end moved: judged against the old end, so a reader who scrolled
        // up in the same frame is let go rather than pulled back.
        let offset = f32::from(scroll.offset().y);
        let end_moved = old_max != max_y && is_near_bottom(0.0, (old_max + offset).max(0.0), 0.0);
        if self.following.get() && (composer || end_moved) {
            self.scroll_end(scroll);
            return;
        }
        if composer {
            return;
        }
        let from_bottom = f32::from(scroll.max_offset().y) + f32::from(scroll.offset().y);
        let near = is_near_bottom(0.0, from_bottom.max(0.0), 0.0);
        if self.following.get() {
            if !near {
                self.following.set(false);
                self.away_at.set(Some(turns));
            }
        } else if near {
            self.following.set(true);
            self.away_at.set(None);
        }
    }

    /// The pill's text when the reader is away from the end.
    fn pill(&self, turns: usize) -> Option<String> {
        (!self.following.get()).then(|| match new_since(turns, self.away_at.get()) {
            0 => "Jump to latest".to_string(),
            n => format!("Jump to latest ({n} new)"),
        })
    }
}

impl Live {
    /// Whether the composer takes room (the Live route's always does).
    fn composer_visible(&self, draft: &str, autohide: bool) -> bool {
        self.live_session_present()
            && (!autohide
                || composer_shown(
                    self.chat.zone || self.chat.grace,
                    self.chat.focused,
                    draft,
                    self.chat.staged.is_some(),
                ))
    }

    fn live_session_present(&self) -> bool {
        self.live_session().is_some()
    }

    /// The "Jump to latest" pill's text while it shows.
    pub fn jump_pill(&self) -> Option<String> {
        self.chat.pill(self.turns.len())
    }

    /// Whether a picture is staged for the next turn.
    pub fn staged_picture(&self) -> bool {
        self.chat.staged.is_some()
    }

    /// The typed draft.
    pub fn draft(&self, cx: &App) -> String {
        self.input.read(cx).value().to_string()
    }
}

// ---- Main: scrolling, reveal, sending ------------------------------------

impl Main {
    /// Whether heard turns are posted on their own (Auto, the default).
    pub fn auto_send(&self) -> bool {
        self.layout
            .panels
            .get(AUTO_SEND_KEY)
            .and_then(Value::as_bool)
            != Some(false)
    }

    pub(crate) fn auto_send_saved(layout: &crate::layout::Layout) -> bool {
        layout.panels.get(AUTO_SEND_KEY).and_then(Value::as_bool) != Some(false)
    }

    pub(super) fn placeholder(auto: bool) -> &'static str {
        if auto {
            "Say something to Naru…"
        } else {
            "draft — say \"send it\" or press Enter to send"
        }
    }

    pub(super) fn set_auto_send(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        if on {
            self.layout.panels.remove(AUTO_SEND_KEY);
        } else {
            self.layout
                .panels
                .insert(AUTO_SEND_KEY.to_string(), Value::Bool(false));
        }
        self.save();
        let input = self.live.input.clone();
        input.update(cx, |s, cx| {
            s.set_placeholder(Self::placeholder(on), window, cx)
        });
        cx.notify();
    }

    /// The person's device picks, from the layout file.
    pub(super) fn device_choice(&self) -> Choice {
        let get = |key: &str| {
            self.layout
                .panels
                .get(key)
                .and_then(Value::as_str)
                .map(str::to_string)
        };
        Choice {
            input: get(INPUT_DEVICE_KEY),
            output: get(OUTPUT_DEVICE_KEY),
        }
    }

    /// Hands the saved picks to the factory that opens the devices.
    pub(super) fn sync_device_choice(&self) {
        *self.live.devices.lock().unwrap() = self.device_choice();
    }

    /// Replaces what lists the devices (headless tests, never a real device).
    pub fn set_device_lister(
        &mut self,
        lister: Arc<dyn Fn() -> (Vec<String>, Vec<String>) + Send + Sync>,
    ) {
        self.live.lister = lister;
    }

    fn toggle_device_menu(&mut self, kind: Kind, cx: &mut Context<Self>) {
        if self.live.chat.menu == Some(kind) {
            self.live.chat.menu = None;
        } else {
            self.live.chat.names = (self.live.lister)();
            self.live.chat.menu = Some(kind);
        }
        cx.notify();
    }

    /// A pick (`None` is Default): saved, handed to the factory, and a joined
    /// audio link restarts on it.
    fn pick_device(&mut self, kind: Kind, name: Option<String>, cx: &mut Context<Self>) {
        let key = match kind {
            Kind::Input => INPUT_DEVICE_KEY,
            Kind::Output => OUTPUT_DEVICE_KEY,
        };
        match name {
            Some(name) => self
                .layout
                .panels
                .insert(key.to_string(), Value::String(name)),
            None => self.layout.panels.remove(key),
        };
        self.save();
        self.live.chat.menu = None;
        self.sync_device_choice();
        if self.live.audio.is_some() {
            self.stop_audio();
            self.join_live(cx);
        }
        cx.notify();
    }

    /// Runs `f` with the window, off whatever is mid-update.
    pub(super) fn with_window(
        &mut self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut Main, &mut Window, &mut Context<Main>) + 'static,
    ) {
        let handle = self.live.window;
        cx.spawn(async move |this, cx| {
            handle
                .update(cx, |_, window, app| {
                    this.update(app, |m, cx| f(m, window, cx)).ok();
                })
                .ok();
        })
        .detach();
    }

    /// A heard utterance in draft mode: appended to the box, or the whole box
    /// sent when it ends with "send it".
    pub(super) fn draft_heard(&mut self, heard: String, cx: &mut Context<Self>) {
        self.with_window(cx, move |m, window, cx| {
            let input = m.live.input.clone();
            let (text, send) = draft_turn(input.read(cx).value().as_ref(), &heard);
            input.update(cx, |s, cx| s.set_value(text, window, cx));
            if send {
                m.send_live(window, cx);
            }
            cx.notify();
        });
    }

    // -- scroll --

    /// "Jump to latest": back to the bottom and following again.
    fn chat_jump(&mut self, cx: &mut Context<Self>) {
        let c = &self.live.chat;
        c.following.set(true);
        c.away_at.set(None);
        c.scroll_end(&self.live.scroll);
        cx.notify();
    }

    /// A key while the transcript has focus.
    fn chat_key(&mut self, key: &str, cx: &mut Context<Self>) {
        let scroll = &self.live.scroll;
        let (offset, max) = (scroll.offset(), scroll.max_offset());
        let page = scroll.bounds().size.height * 0.9;
        let line = px(40.);
        let y = match key {
            "up" => offset.y + line,
            "down" => offset.y - line,
            "pageup" => offset.y + page,
            "pagedown" => offset.y - page,
            "home" => px(0.),
            "end" => -max.y,
            _ => return,
        };
        scroll.set_offset(point(offset.x, y.clamp(-max.y, px(0.))));
        cx.notify();
    }

    // -- composer reveal --

    /// The pointer moved over the chat.
    fn chat_pointer(&mut self, at: gpui::Point<Pixels>, cx: &mut Context<Self>) {
        let c = &self.live.chat;
        let Some(body) = c.body.get() else {
            return;
        };
        let composer_top = c.composer.get().map(|b| f32::from(b.top()));
        let inside = at.x >= body.left()
            && at.x <= body.right()
            && in_reveal_zone(f32::from(at.y), f32::from(body.bottom()), composer_top);
        self.chat_zone(inside, cx);
    }

    /// The pointer is in (or out of) the reveal zone.
    pub(super) fn chat_zone(&mut self, inside: bool, cx: &mut Context<Self>) {
        let c = &mut self.live.chat;
        if inside {
            c.hide = None;
            c.grace = false;
            if !c.zone {
                c.zone = true;
                cx.notify();
            }
        } else if c.zone {
            c.zone = false;
            self.hide_later(cx);
        }
    }

    /// The composer stays one [`HIDE_DELAY`] more, unless the pointer is back.
    fn hide_later(&mut self, cx: &mut Context<Self>) {
        let c = &mut self.live.chat;
        c.grace = true;
        c.hide = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(HIDE_DELAY).await;
            this.update(cx, |m, cx| {
                m.live.chat.hide = None;
                m.live.chat.grace = false;
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// The input gained or lost focus. A blur with the pointer away still
    /// waits the hide delay.
    pub(super) fn chat_focus(&mut self, focused: bool, cx: &mut Context<Self>) {
        self.live.chat.focused = focused;
        if focused {
            self.live.chat.hide = None;
            self.live.chat.grace = false;
        } else if !self.live.chat.zone {
            self.hide_later(cx);
        }
        cx.notify();
    }

    // -- pictures --

    /// Stages a PNG (replacing one already staged).
    fn stage_png(&mut self, png: Vec<u8>, cx: &mut Context<Self>) {
        let size = super::thumb_size(&png);
        let c = &mut self.live.chat;
        c.staged = Some(Staged {
            png_base64: base64::engine::general_purpose::STANDARD.encode(&png),
            image: Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Png, png)),
            size,
        });
        self.live.action_error = None;
        cx.notify();
    }

    /// ⌘V into the composer: an image on the clipboard is staged and the
    /// paste is taken; anything else is left to the input.
    fn paste_into_chat(&mut self, item: &ClipboardItem, cx: &mut Context<Self>) -> bool {
        let Some(bytes) = item.entries().iter().find_map(|e| match e {
            ClipboardEntry::Image(image) => Some(image.bytes.clone()),
            _ => None,
        }) else {
            return false;
        };
        match to_png(&bytes) {
            Ok(png) => self.stage_png(png, cx),
            Err(e) => {
                self.live.action_error = Some(e);
                cx.notify();
            }
        }
        true
    }

    /// Files picked or dropped: the first picture is staged, any other file
    /// (the server takes only pictures) adds its absolute path to the draft.
    /// Sniffing and converting run off the main thread, and a file far over
    /// serve's cap is never read: it counts as a plain file.
    pub fn stage_paths(
        &mut self,
        paths: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.live.live_session().is_none() {
            return;
        }
        let work = cx
            .background_executor()
            .spawn(async move { paths.into_iter().map(read_picked).collect::<Vec<_>>() });
        cx.spawn_in(window, async move |this, cx| {
            let picked = work.await;
            this.update_in(cx, |m, window, cx| m.apply_picked(picked, window, cx))
                .ok();
        })
        .detach();
    }

    fn apply_picked(&mut self, picked: Vec<Picked>, window: &mut Window, cx: &mut Context<Self>) {
        let (mut staged, mut words) = (false, Vec::new());
        for pick in picked {
            match pick {
                Picked::Png(png) if !staged => {
                    self.stage_png(png, cx);
                    staged = true;
                }
                Picked::Png(_) => {}
                Picked::File(path) => words.push(path),
                Picked::Failed(e) => self.live.action_error = Some(e),
            }
        }
        let input = self.live.input.clone();
        let mut text = input.read(cx).value().to_string();
        for path in words {
            text = append_heard(&text, &path);
        }
        if text != input.read(cx).value().as_ref() {
            input.update(cx, |s, cx| s.set_value(text, window, cx));
        }
        cx.notify();
    }

    /// The paperclip: an open panel, then the picks.
    fn attach_prompt(&mut self, window: &Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: None,
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picked.await {
                this.update_in(cx, |m, window, cx| m.stage_paths(paths, window, cx))
                    .ok();
            }
        })
        .detach();
    }

    /// Posts a turn carrying the staged picture (`typed`: from the box, which
    /// is cleared with it on success if it still holds what was sent). The
    /// picture is taken out at send time, so no other turn carries it, and put
    /// back on failure.
    pub(super) fn post_image_turn(&mut self, text: String, typed: bool, cx: &mut Context<Self>) {
        let Some(serve) = self.live.serve.clone() else {
            self.live.sending = false;
            return;
        };
        let Some(staged) = self.live.chat.staged.take() else {
            self.live.sending = false;
            return;
        };
        let png = staged.png_base64.clone();
        self.live.action_error = None;
        let sent = text.clone();
        let call = cx.background_executor().spawn(async move {
            serve.post(
                "/api/live/utterance",
                &json!({"text": text, "image": {"png_base64": png}}),
            )
        });
        cx.notify();
        cx.spawn(async move |this, cx| {
            let answer = call.await;
            this.update(cx, |m, cx| {
                if typed {
                    m.live.sending = false;
                }
                match answer {
                    Ok(_) => {
                        if typed {
                            m.with_window(cx, move |m, window, cx| {
                                let input = m.live.input.clone();
                                if input.read(cx).value().trim() == sent {
                                    input.update(cx, |s, cx| s.set_value("", window, cx));
                                }
                            });
                        }
                    }
                    Err(e) => {
                        m.live.action_error = Some(e);
                        if m.live.chat.staged.is_none() {
                            m.live.chat.staged = Some(staged);
                        }
                    }
                }
                m.live_poll_now();
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}

// ---- drawing ------------------------------------------------------------

/// Brings the composer's idea of the input's focus up to what the window
/// says (the Chat panel's render calls it): the focus events alone are
/// missed while the window is not active.
pub fn sync_focus(main: &WeakEntity<Main>, window: &Window, cx: &mut App) {
    let Some(main) = main.upgrade() else {
        return;
    };
    let now = {
        let state = main.read(cx);
        let handle = gpui::Focusable::focus_handle(state.live.input.read(cx), cx);
        let now = handle.is_focused(window);
        (state.live.chat.focused != now).then_some(now)
    };
    if let Some(now) = now {
        main.update(cx, |m, cx| m.chat_focus(now, cx));
    }
}

/// The transcript with its "Jump to latest" pill.
pub(super) fn transcript(
    main: &WeakEntity<Main>,
    live: &Live,
    settle: Option<bool>,
    rows: impl IntoIterator<Item = AnyElement>,
    cx: &App,
) -> AnyElement {
    let chat = &live.chat;
    // Only a transcript that is drawn settles the follow (the route also
    // builds one it then drops).
    if let Some(shown) = settle {
        chat.settle(&live.scroll, live.turns.len(), shown);
    }
    let pill = chat.pill(live.turns.len());
    let (keys, jump, focus) = (main.clone(), main.clone(), chat.focus.clone());
    // Painted after the scroller's offset is applied: a scroll to the end has landed.
    let painted = chat.pinned.clone();
    let scroller = div()
        .id("live-turns")
        .role(Role::Group)
        .accessibility_id("live-turns")
        .aria_label("Transcript")
        .debug_selector(|| "live-turns".to_string())
        .track_scroll(&live.scroll)
        .track_focus(&chat.focus)
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            window.focus(&focus, cx);
        })
        .on_key_down(move |event: &KeyDownEvent, _, cx| {
            let key = event.keystroke.key.clone();
            keys.update(cx, |m, cx| m.chat_key(&key, cx)).ok();
        })
        .flex_1()
        .min_h(px(0.))
        .overflow_y_scroll()
        // `.live-transcript`: no frame, .75rem padding (the rows carry the gaps).
        .flex()
        .flex_col()
        .p(tokens::SPACE_0_75)
        .children(rows);
    div()
        .relative()
        .flex()
        .flex_col()
        .flex_1()
        .min_h(px(0.))
        .child(scroller)
        .child(
            canvas(|_, _, _| (), move |_, _, _, _| painted.set(false))
                .absolute()
                .size_0(),
        )
        .when_some(pill, |d, label| {
            d.child(
                div()
                    .absolute()
                    // Out of the reveal zone while the composer is hidden, so
                    // reaching for the pill does not pop the composer up
                    // under it and move it away from the pointer.
                    .bottom(px(if settle == Some(true) {
                        10.
                    } else {
                        REVEAL_ZONE + 8.
                    }))
                    .left_0()
                    .right_0()
                    .flex()
                    .justify_center()
                    .child(
                        theme::button(
                            tagged("live-jump-latest".to_string(), label.clone())
                                .role(Role::Button),
                            true,
                            true,
                            cx,
                        )
                        .child(label)
                        .on_click(move |_, _, cx| {
                            jump.update(cx, |m, cx| m.chat_jump(cx)).ok();
                        }),
                    ),
            )
        })
        .into_any_element()
}

/// Whether the composer is drawn now (for [`transcript`]'s pinning).
pub(super) fn composer_on(live: &Live, cx: &App, autohide: bool) -> bool {
    live.composer_visible(&live.draft(cx), autohide)
}

/// The composer: the staged picture, the input row, the device menu and the
/// hint line. `None` without a session, or hidden (auto-hide, Chat panel).
pub(super) fn composer(
    main: &WeakEntity<Main>,
    state: &Main,
    autohide: bool,
    cx: &App,
) -> Option<AnyElement> {
    let live = &state.live;
    if !composer_on(live, cx, autohide) {
        // Hidden: no box to hover, so the reveal zone is the bottom strip
        // alone (the web's `composerTop: null`), not the last shown box.
        live.chat.composer.set(None);
        return None;
    }
    let chat = &live.chat;
    let p = theme::palette(cx);
    let auto = state.auto_send();
    let debug = cfg!(debug_assertions);
    let choice = state.device_choice();
    let (send, auto_main, mic, attach, paste, clear) = (
        main.clone(),
        main.clone(),
        main.clone(),
        main.clone(),
        main.clone(),
        main.clone(),
    );
    let probe = chat.composer.clone();
    let mic_mode = live.mic().clone();
    let connecting = mic_mode == super::Mic::Connecting;

    let staged = chat.staged.as_ref().map(|s| {
        let (w, h) = s.size;
        let scale = (48.0 / w).min(48.0 / h).min(1.0);
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                tagged("live-staged-image".to_string(), "Picture staged")
                    .role(Role::Group)
                    .child(
                        img(s.image.clone())
                            .w(px(w * scale))
                            .h(px(h * scale))
                            .rounded(tokens::RADIUS_SM),
                    ),
            )
            .child(
                button("live-staged-image-remove".to_string(), "×", cx).on_click(
                    move |_, _, cx| {
                        clear
                            .update(cx, |m, cx| {
                                m.live.chat.staged = None;
                                cx.notify();
                            })
                            .ok();
                    },
                ),
            )
    });

    // The choosers are icons, as the web's microphone source is its sliders
    // (`SlidersMark`, title "Microphone source"); the speaker, which the web
    // has no chooser for, is its speaker glyph. The label keeps the choice.
    let device = |kind: Kind, label: &str, picked: &Option<String>| {
        let id = format!("live-device-{}", kind.id());
        let text = format!("{label}: {}", picked.as_deref().unwrap_or("Default"));
        let (glyph, title) = match kind {
            Kind::Input => (Glyph::Sliders, "Microphone source"),
            Kind::Output => (Glyph::Speaker, "Speaker"),
        };
        let main = main.clone();
        theme::button(
            tip(tagged(id, text.clone()).role(Role::Button), title),
            chat.menu == Some(kind),
            true,
            cx,
        )
        .child(glyph.icon(16.))
        .on_click(move |_, _, cx| {
            main.update(cx, |m, cx| m.toggle_device_menu(kind, cx)).ok();
        })
    };
    let menu = chat.menu.map(|kind| {
        let names = match kind {
            Kind::Input => &chat.names.0,
            Kind::Output => &chat.names.1,
        };
        let current = match kind {
            Kind::Input => &choice.input,
            Kind::Output => &choice.output,
        };
        let options = std::iter::once(None)
            .chain(names.iter().cloned().map(Some))
            .enumerate()
            .map(|(i, name)| {
                let main = main.clone();
                let text = name.clone().unwrap_or_else(|| "Default".to_string());
                theme::button(
                    tagged(
                        format!("live-device-option-{}-{i}", kind.id()),
                        text.clone(),
                    )
                    .role(Role::Button),
                    *current == name,
                    true,
                    cx,
                )
                .child(text)
                .on_click(move |_, _, cx| {
                    let name = name.clone();
                    main.update(cx, |m, cx| m.pick_device(kind, name, cx)).ok();
                })
            });
        div().flex().flex_wrap().gap_1().children(options)
    });

    let row = div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_2()
        .child(
            div()
                .flex_1()
                .min_w(px(160.))
                .debug_selector(|| "live-input".to_string())
                .capture_action(move |_: &Paste, _, cx| {
                    if let Some(item) = cx.read_from_clipboard()
                        && paste
                            .update(cx, |m, cx| m.paste_into_chat(&item, cx))
                            .unwrap_or(false)
                    {
                        cx.stop_propagation();
                    }
                })
                .child(
                    Input::new(&live.input)
                        .accessibility_id("live-input")
                        .aria_label("Message to Naru"),
                ),
        )
        .child(device(Kind::Input, "Mic", &choice.input))
        .child(device(Kind::Output, "Speaker", &choice.output))
        .child(
            theme::button(
                tagged(
                    "live-auto-send".to_string(),
                    if auto { "Auto" } else { "Draft" },
                )
                .role(Role::Switch),
                auto,
                true,
                cx,
            )
            .child(if auto { "Auto" } else { "Draft" })
            .on_click(move |_, window, cx| {
                auto_main
                    .update(cx, |m, cx| {
                        let on = !m.auto_send();
                        m.set_auto_send(on, window, cx)
                    })
                    .ok();
            }),
        )
        .child({
            let on = matches!(&mic_mode, super::Mic::Mode(m) if m == "live");
            let b = theme::button(
                tip(
                    tagged(
                        "live-composer-mic".to_string(),
                        mic_mode.label().to_string(),
                    )
                    .role(Role::Switch),
                    if on { "Stop listening" } else { "Listen" },
                ),
                on,
                !connecting,
                cx,
            )
            .child(Glyph::Mic.icon(19.));
            if connecting {
                b
            } else {
                b.on_click(move |_, _, cx| {
                    mic.update(cx, |m, _| m.toggle_mic()).ok();
                })
            }
        })
        .child(
            icon_button(
                "live-attach",
                "Attach",
                "Attach a picture",
                Glyph::Paperclip,
                cx,
            )
            .on_click(move |_, window, cx| {
                attach.update(cx, |m, cx| m.attach_prompt(window, cx)).ok();
            }),
        )
        .child(
            icon_button("live-send", "Send", "Send (Enter)", Glyph::Send, cx).on_click(
                move |_, window, cx| {
                    send.update(cx, |m, cx| m.send_live(window, cx)).ok();
                },
            ),
        );

    let hint = format!(
        "Microphone: {} · Speaker: {}",
        shown_name(debug, choice.input.as_deref()),
        shown_name(debug, choice.output.as_deref())
    );
    Some(
        div()
            .relative()
            .flex()
            .flex_col()
            .gap_1()
            .children(staged)
            .children(menu)
            .child(row)
            .child(
                tagged("live-device-hint".to_string(), hint.clone())
                    .role(Role::Label)
                    .text_size(tokens::TEXT_XS)
                    .text_color(p.muted)
                    .child(hint),
            )
            .child(
                canvas(move |bounds, _, _| probe.set(Some(bounds)), |_, _, _, _| {})
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full(),
            )
            .into_any_element(),
    )
}

/// The chat body's extras: the bounds probe, the pointer (the composer's
/// reveal) and the drop of files.
pub(super) fn body<
    E: InteractiveElement + StatefulInteractiveElement + ParentElement + Styled + 'static,
>(
    el: E,
    main: &WeakEntity<Main>,
    live: &Live,
) -> E {
    let probe = live.chat.body.clone();
    let (moved, pressed, left, dropped) = (main.clone(), main.clone(), main.clone(), main.clone());
    // A press counts as the pointer arriving too (a synthetic click moves
    // the pointer without a move event).
    el.capture_any_mouse_down(move |event, _, cx| {
        pressed
            .update(cx, |m, cx| m.chat_pointer(event.position, cx))
            .ok();
    })
    .on_mouse_move(move |event, _, cx| {
        moved
            .update(cx, |m, cx| m.chat_pointer(event.position, cx))
            .ok();
    })
    .on_drop(move |paths: &ExternalPaths, window, cx| {
        let paths = paths.paths().to_vec();
        dropped
            .update(cx, |m, cx| m.stage_paths(paths, window, cx))
            .ok();
    })
    .child(
        canvas(move |bounds, _, _| probe.set(Some(bounds)), |_, _, _, _| {})
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
    )
    .on_hover(move |over, _, cx| {
        if !over {
            left.update(cx, |m, cx| m.chat_zone(false, cx)).ok();
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn turn(id: i64, role: &str) -> Turn {
        serde_json::from_value(json!({"id": id, "role": role, "text": "x"})).unwrap()
    }

    #[test]
    fn near_the_bottom_means_within_48px() {
        assert!(is_near_bottom(952.0, 1000.0, 0.0));
        assert!(is_near_bottom(500.0, 1000.0, 452.0));
        assert!(is_near_bottom(1000.0, 1000.0, 0.0));
        assert!(!is_near_bottom(951.0, 1000.0, 0.0));
        assert!(!is_near_bottom(0.0, 1000.0, 500.0));
    }

    #[test]
    fn new_turns_count_from_the_moment_the_reader_left() {
        assert_eq!(new_since(10, None), 0);
        assert_eq!(new_since(10, Some(10)), 0);
        assert_eq!(new_since(13, Some(10)), 3);
        assert_eq!(new_since(8, Some(10)), 0);
    }

    #[test]
    fn only_the_persons_own_newer_turn_forces_follow() {
        let turns = [turn(1, "user"), turn(2, "naru"), turn(3, "naru")];
        assert!(own_turn_since(&turns, 0));
        assert!(!own_turn_since(&turns, 1));
        let more = [turn(1, "user"), turn(4, "user")];
        assert!(own_turn_since(&more, 3));
        assert!(!own_turn_since(&more, 4));
        assert!(!own_turn_since(&[], 0));
    }

    #[test]
    fn the_composer_shows_for_hover_focus_a_draft_or_a_picture() {
        assert!(!composer_shown(false, false, "", false));
        assert!(composer_shown(true, false, "", false));
        assert!(composer_shown(false, true, "", false));
        assert!(composer_shown(false, false, "x", false));
        assert!(composer_shown(false, false, "", true));
    }

    #[test]
    fn the_reveal_zone_is_the_bottom_72px_or_the_shown_box() {
        assert!(in_reveal_zone(950.0, 1000.0, None));
        assert!(in_reveal_zone(928.0, 1000.0, None));
        assert!(!in_reveal_zone(927.0, 1000.0, None));
        assert!(!in_reveal_zone(1001.0, 1000.0, None));
        // A tall shown box extends the zone up to its own top.
        assert!(in_reveal_zone(800.0, 1000.0, Some(790.0)));
        assert!(!in_reveal_zone(780.0, 1000.0, Some(790.0)));
    }

    #[test]
    fn a_closing_send_it_is_stripped_whatever_the_case_and_punctuation() {
        let s = |t: &str| strip_send_it(t);
        assert_eq!(s("fix the build send it").as_deref(), Some("fix the build"));
        assert_eq!(
            s("Fix the build. Send it.").as_deref(),
            Some("Fix the build.")
        );
        assert_eq!(
            s("fix the build, send it!").as_deref(),
            Some("fix the build")
        );
        assert_eq!(
            s("fix the build — SEND IT").as_deref(),
            Some("fix the build")
        );
        assert_eq!(s("Send, it.").as_deref(), Some(""));
        assert_eq!(s("send it").as_deref(), Some(""));
    }

    #[test]
    fn send_it_mid_sentence_or_inside_a_word_is_left_alone() {
        assert_eq!(strip_send_it("send it to Bob tomorrow"), None);
        assert_eq!(strip_send_it("please resend it"), None);
        assert_eq!(strip_send_it("send item"), None);
        assert_eq!(strip_send_it("yes"), None);
    }

    #[test]
    fn heard_pieces_join_with_one_space_and_start_an_empty_box_cleanly() {
        assert_eq!(append_heard("", " yes "), "yes");
        assert_eq!(append_heard("one", "two"), "one two");
        assert_eq!(append_heard("one\n", "two"), "one\ntwo");
        assert_eq!(append_heard("one", "  "), "one");
    }

    #[test]
    fn a_draft_turn_appends_short_ones_and_sends_on_a_closing_send_it() {
        assert_eq!(draft_turn("", "no"), ("no".to_string(), false));
        assert_eq!(draft_turn("first", "3"), ("first 3".to_string(), false));
        assert_eq!(
            draft_turn("first part", "and the rest. Send it."),
            ("first part and the rest.".to_string(), true)
        );
        assert_eq!(
            draft_turn("edited draft", "send it"),
            ("edited draft".to_string(), true)
        );
    }

    #[test]
    fn a_staged_image_wins_over_pending_ink() {
        assert_eq!(media_for_turn(false, false), Media::None);
        assert_eq!(media_for_turn(true, false), Media::Image);
        assert_eq!(media_for_turn(false, true), Media::Ink);
        assert_eq!(media_for_turn(true, true), Media::Image);
    }

    #[test]
    fn a_picture_becomes_a_png_within_serves_cap_and_anything_else_is_refused() {
        let png = {
            let mut out = std::io::Cursor::new(Vec::new());
            image::DynamicImage::new_rgb8(2, 2)
                .write_to(&mut out, image::ImageFormat::Png)
                .unwrap();
            out.into_inner()
        };
        assert_eq!(to_png(&png).unwrap(), png);
        let tiff = {
            let mut out = std::io::Cursor::new(Vec::new());
            image::DynamicImage::new_rgb8(2, 2)
                .write_to(&mut out, image::ImageFormat::Tiff)
                .unwrap();
            out.into_inner()
        };
        assert!(to_png(&tiff).unwrap().starts_with(b"\x89PNG"));
        let jpeg = {
            let mut out = std::io::Cursor::new(Vec::new());
            image::DynamicImage::new_rgb8(2, 2)
                .write_to(&mut out, image::ImageFormat::Jpeg)
                .unwrap();
            out.into_inner()
        };
        assert!(to_png(&jpeg).unwrap().starts_with(b"\x89PNG"));
        assert_eq!(to_png(b"just some words").unwrap_err(), NOT_A_PICTURE);
        let mut big = b"\x89PNG\r\n\x1a\n".to_vec();
        big.resize(naru::core::LIVE_INK_MAX + 1, 0);
        assert!(to_png(&big).unwrap_err().contains("at most 8 MB"));
    }

    #[test]
    fn device_names_read_as_the_pick_or_the_default() {
        assert_eq!(shown_name(false, Some("Mic A")), "Mic A");
        assert_eq!(shown_name(false, None), "system default");
        assert_eq!(shown_name(true, None), "BlackHole 2ch (debug build)");
    }
}
