//! The live whiteboard (task 2896, part C): what the Live screen shows beside
//! the conversation. Boards are pictures an agent pushes (`naru live board
//! push`); `GET /api/live` carries them as bodiless summaries, oldest first,
//! and the one showing is loaded through `GET /api/live/boards/{id}/render`
//! (a document under the render CSP) in a web view.
//!
//! The pure parts are a port of `frontend/src/liveBoard.ts`: which board is
//! showing, stepping, and the rule that **each push replaces what is
//! showing** (a board the view has not seen jumps to the newest, even from a
//! step back; a poll with nothing new leaves the step where it was).
//!
//! The web view is `gpui-webview` (wry, WKWebView): a native view attached to
//! the GPUI window. Behind [`Surface`] so headless tests never create one.

use gpui::{AnyElement, App, Window};
use serde::Deserialize;
use std::rc::Rc;

/// One board of `GET /api/live`'s `boards` (bodiless).
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Board {
    pub id: i64,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub title: Option<String>,
    /// When the board was pinned (`null` = not pinned).
    #[serde(default)]
    pub pinned_at: Option<String>,
}

/// What a board is called: its title, or (blank or absent) its kind.
pub fn name(board: &Board) -> String {
    match board.title.as_deref().map(str::trim) {
        Some(t) if !t.is_empty() => t.to_string(),
        _ if !board.kind.is_empty() => board.kind.clone(),
        _ => format!("board {}", board.id),
    }
}

/// The newest board id (the max, not the last element: the order is not
/// trusted).
pub fn newest_id(boards: &[Board]) -> Option<i64> {
    boards.iter().map(|b| b.id).max()
}

/// An index that is certainly in range: `None` with nothing to show, else
/// 0..count-1; no index yet means the newest.
pub fn clamp(index: Option<usize>, count: usize) -> Option<usize> {
    match (count, index) {
        (0, _) => None,
        (n, None) => Some(n - 1),
        (n, Some(i)) => Some(i.min(n - 1)),
    }
}

/// Back or forward one, and no further at either end (no wrap-around).
pub fn step(index: Option<usize>, delta: isize, count: usize) -> Option<usize> {
    let from = clamp(index, count)?;
    clamp(Some(from.saturating_add_signed(delta)), count)
}

/// What the panel is showing and how much of the history it has taken in.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct View {
    pub index: Option<usize>,
    /// The newest board id already accounted for.
    pub seen: Option<i64>,
}

/// The view after a poll (`boardViewFor`): an empty list resets it whole; a
/// board id not seen yet jumps to the newest; otherwise the step is kept,
/// clamped (the poll's window of the newest twenty can slide under it).
pub fn view_for(view: &View, boards: &[Board]) -> View {
    let Some(newest) = newest_id(boards) else {
        return View::default();
    };
    if view.seen.is_none_or(|seen| newest > seen) {
        return View {
            index: boards.iter().position(|b| b.id == newest),
            seen: Some(newest),
        };
    }
    View {
        index: clamp(view.index, boards.len()),
        seen: view.seen,
    }
}

/// The board the view shows.
pub fn shown<'a>(boards: &'a [Board], view: &View) -> Option<&'a Board> {
    boards.get(clamp(view.index, boards.len())?)
}

/// The native label: `2/3: <title or kind>`, or `No board`.
pub fn label(boards: &[Board], view: &View) -> String {
    match clamp(view.index, boards.len()) {
        Some(i) => format!("{}/{}: {}", i + 1, boards.len(), name(&boards[i])),
        None => "No board".to_string(),
    }
}

/// The count the toolbar shows (`.live-board-count`): `2/3`, or empty with no
/// board.
pub fn count(boards: &[Board], view: &View) -> String {
    clamp(view.index, boards.len())
        .map(|i| format!("{}/{}", i + 1, boards.len()))
        .unwrap_or_default()
}

/// Whether a board's body is drawn natively as markdown (`boardRender`'s
/// `markdown`); every other kind goes to the web view.
pub fn is_markdown(board: &Board) -> bool {
    board.kind == "markdown"
}

// ---- the global history (a port of `liveBoard.ts`, naru task 1735) ------

/// One page of `GET /api/live/boards` (`LiveBoardHistoryPage`).
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Page {
    #[serde(default)]
    pub boards: Vec<Board>,
    #[serde(default)]
    pub pinned: Vec<Board>,
    #[serde(default)]
    pub has_more: bool,
}

/// The history pages loaded so far, every pinned board, and whether older
/// boards remain (`BoardHistory`). Same shape as a page.
pub type History = Page;

/// The path of a history page: the first, or the one below `before`.
pub fn history_path(before: Option<i64>) -> String {
    match before {
        Some(b) => format!("/api/live/boards?limit=10&before={b}"),
        None => "/api/live/boards?limit=10".to_string(),
    }
}

/// Every board the panel steps through (`mergeBoards`): the loaded pages,
/// the pinned boards and the poll's, by id, oldest first; a history or pinned
/// row wins over the poll's, and the pinned list decides the pin state.
pub fn merge(history: &History, poll: &[Board]) -> Vec<Board> {
    let mut by_id = std::collections::BTreeMap::new();
    for b in poll.iter().chain(&history.pinned).chain(&history.boards) {
        by_id.insert(b.id, b.clone());
    }
    by_id
        .into_values()
        .map(|mut b| {
            b.pinned_at = history
                .pinned
                .iter()
                .find(|p| p.id == b.id)
                .and_then(|p| p.pinned_at.clone());
            b
        })
        .collect()
}

/// The `before` cursor for the next page (`olderCursor`): the oldest loaded
/// or polled board, pinned-only rows left out.
pub fn older_cursor(history: &History, poll: &[Board]) -> Option<i64> {
    history.boards.iter().chain(poll).map(|b| b.id).min()
}

/// The history after the first page is (re)fetched (`foldFirstPage`).
pub fn fold_first_page(prev: &History, page: Page) -> History {
    let page_oldest = page.boards.iter().map(|b| b.id).min();
    let kept: Vec<Board> = match page_oldest {
        Some(oldest) if page.has_more => prev
            .boards
            .iter()
            .filter(|b| b.id < oldest)
            .cloned()
            .collect(),
        _ => Vec::new(),
    };
    let has_more = if kept.is_empty() {
        page.has_more
    } else {
        prev.has_more
    };
    History {
        boards: kept.into_iter().chain(page.boards).collect(),
        pinned: page.pinned,
        has_more,
    }
}

/// The history after an older page arrives (`foldOlderPage`).
pub fn fold_older_page(prev: &History, page: Page) -> History {
    let mut boards = prev.boards.clone();
    for b in page.boards {
        if !boards.iter().any(|k| k.id == b.id) {
            boards.push(b);
        }
    }
    History {
        boards,
        pinned: page.pinned,
        has_more: page.has_more,
    }
}

/// Keeps the view on the same board when the list changes under it
/// (`retargetBoardView`): an older page prepends rows.
pub fn retarget(view: &View, prev: &[Board], next: &[Board]) -> View {
    let Some(showing) = shown(prev, view) else {
        return view.clone();
    };
    match next.iter().position(|b| b.id == showing.id) {
        Some(i) if Some(i) != view.index => View {
            index: Some(i),
            seen: view.seen,
        },
        _ => view.clone(),
    }
}

// ---- zoom (a port of `liveBoardZoom.ts`, naru task 2314) -----------------

pub const MIN_ZOOM: f32 = 0.25;
pub const MAX_ZOOM: f32 = 4.0;
/// One press of + or −.
pub const ZOOM_STEP: f32 = 1.25;

pub fn clamp_zoom(zoom: f32) -> f32 {
    if zoom.is_finite() {
        zoom.clamp(MIN_ZOOM, MAX_ZOOM)
    } else {
        1.0
    }
}

/// The zoom one press lands on (`dir` 1 or -1); a step through 100% snaps
/// to it.
pub fn step_zoom(zoom: f32, dir: i32) -> f32 {
    let next = clamp_zoom(zoom * ZOOM_STEP.powi(dir));
    if (zoom < 1.0 && next > 1.0) || (zoom > 1.0 && next < 1.0) {
        1.0
    } else {
        next
    }
}

/// The zoom as its reset button shows it.
pub fn zoom_label(zoom: f32) -> String {
    format!("{}%", (zoom * 100.0).round() as i64)
}

/// The URL the web view loads for board `id`.
pub fn render_url(base: &str, id: i64) -> String {
    format!("{}/api/live/boards/{id}/render", base.trim_end_matches('/'))
}

/// Whether the web view is showing: on the Live screen with a board, and no
/// overlay (a native view covers GPUI popovers) open.
pub fn web_visible(on_live: bool, has_board: bool, overlay: bool) -> bool {
    on_live && has_board && !overlay
}

/// Whether the web view may navigate to `url`: `about:blank` / `about:srcdoc`,
/// or a board's render route under `base` (`<base>/api/live/boards/<id>/...`,
/// the id all digits, no dot segments or escapes). An agent-pushed html board
/// is arbitrary markup: this keeps it from sending the view anywhere else.
pub fn navigation_allowed(base: &str, url: &str) -> bool {
    if url == "about:blank" || url == "about:srcdoc" {
        return true;
    }
    let prefix = format!("{}/api/live/boards/", base.trim_end_matches('/'));
    let Some(rest) = url.strip_prefix(&prefix) else {
        return false;
    };
    let path = rest.split(['?', '#']).next().unwrap_or_default();
    let mut parts = path.split('/');
    let id_ok = parts
        .next()
        .is_some_and(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()));
    id_ok && parts.all(|p| p != ".." && p != "." && !p.contains(['%', '\\']))
}

/// The web view, as the screen drives it.
pub trait Surface {
    /// Starts loading `url`; an error means nothing was asked of the view.
    fn load(&mut self, url: &str, cx: &mut App) -> Result<(), String>;
    /// Shows `html` as the page (the Files tab's html preview, task 2926).
    fn load_html(&mut self, html: &str, cx: &mut App) -> Result<(), String> {
        let _ = (html, cx);
        Err("this view cannot show a page".to_string())
    }
    fn set_visible(&mut self, visible: bool, cx: &mut App);
    /// Sets the page zoom (1.0 = 100%); the tests' surface ignores it.
    fn zoom(&mut self, scale: f64, cx: &mut App) {
        let _ = (scale, cx);
    }
    /// What the screen draws in the board area; `None` for a surface with no
    /// drawing of its own (the tests').
    fn element(&self) -> Option<AnyElement>;
    /// A still of what the view shows (the pen draws over it, task 2984);
    /// `done` runs on the main thread. The tests' surface has none.
    fn snapshot(&mut self, cx: &mut App, done: Box<dyn FnOnce(Result<Snap, String>)>) {
        let _ = cx;
        done(Err("this view has no snapshot".to_string()));
    }
    /// The page's scroll (`scrollX`, `scrollY`, CSS px), `None` when it
    /// cannot be read; `done` may run on any thread.
    fn scroll(&mut self, cx: &mut App, done: ScrollDone) {
        let _ = cx;
        done(None);
    }
    /// Takes the page-load notices: the URL each time a page finishes
    /// loading. `None` once taken, and for a surface that sends none.
    fn loads(&mut self) -> Option<futures::channel::mpsc::UnboundedReceiver<String>> {
        None
    }
    /// Runs `js` in the page (a plugin pane's replies, task 3029); the tests'
    /// surface records it.
    fn eval(&mut self, js: &str, cx: &mut App) {
        let _ = (js, cx);
    }
    /// Takes the messages the page posts through `window.ipc`, one JSON text
    /// each. `None` once taken, and for a surface that has none.
    fn messages(&mut self) -> Option<futures::channel::mpsc::UnboundedReceiver<String>> {
        None
    }
}

pub use crate::capture::Snap;

/// Where [`Surface::scroll`] answers.
pub type ScrollDone = Box<dyn FnOnce(Option<(f32, f32)>) + Send>;

/// Makes the surface, on the main thread with the window to attach to.
pub type SurfaceFactory = Rc<dyn Fn(&mut Window, &mut App) -> Result<Box<dyn Surface>, String>>;

/// A `gpui-webview` web view attached to the window, and its page-load
/// notices and `window.ipc` messages until taken.
pub(crate) struct Web(
    pub(crate) gpui::Entity<gpui_webview::WebView>,
    pub(crate) Option<futures::channel::mpsc::UnboundedReceiver<String>>,
    pub(crate) Option<futures::channel::mpsc::UnboundedReceiver<String>>,
);

impl Surface for Web {
    fn load(&mut self, url: &str, cx: &mut App) -> Result<(), String> {
        self.0
            .update(cx, |w, _| w.raw().load_url(url).map_err(|e| e.to_string()))
    }

    fn load_html(&mut self, html: &str, cx: &mut App) -> Result<(), String> {
        self.0.update(cx, |w, _| {
            w.raw().load_html(html).map_err(|e| e.to_string())
        })
    }

    fn set_visible(&mut self, visible: bool, cx: &mut App) {
        self.0.update(cx, |w, _| {
            let _ = w.set_visible(visible);
        });
    }

    fn zoom(&mut self, scale: f64, cx: &mut App) {
        self.0.update(cx, |w, _| {
            let _ = w.raw().zoom(scale);
        });
    }

    fn element(&self) -> Option<AnyElement> {
        Some(gpui::IntoElement::into_any_element(self.0.clone()))
    }

    fn snapshot(&mut self, cx: &mut App, done: Box<dyn FnOnce(Result<Snap, String>)>) {
        crate::capture::web_snapshot(self.0.read(cx).raw(), done);
    }

    fn scroll(&mut self, cx: &mut App, done: ScrollDone) {
        let done = std::sync::Mutex::new(Some(done));
        // A refused call drops `done` unanswered; the caller reads that as
        // no scroll.
        let _ = self.0.read(cx).raw().evaluate_script_with_callback(
            "[window.scrollX, window.scrollY]",
            move |answer| {
                let at = serde_json::from_str::<(f32, f32)>(&answer).ok();
                if let Some(done) = done.lock().ok().and_then(|mut d| d.take()) {
                    done(at);
                }
            },
        );
    }

    fn loads(&mut self) -> Option<futures::channel::mpsc::UnboundedReceiver<String>> {
        self.1.take()
    }

    fn eval(&mut self, js: &str, cx: &mut App) {
        // A refused script (no page yet) is dropped: the frame asks again.
        self.0.update(cx, |w, _| {
            let _ = w.raw().evaluate_script(js);
        });
    }

    fn messages(&mut self) -> Option<futures::channel::mpsc::UnboundedReceiver<String>> {
        self.2.take()
    }
}

/// The real thing, for the app (`main.rs`), confined to serve's board routes
/// under `base` by [`navigation_allowed`]. wry's navigation handler is given
/// only the URL, so it covers subframes as well as the main frame: a board's
/// own iframes may load `about:blank` / `about:srcdoc` or other board routes
/// and nothing else (a board is a self-contained document under the render
/// CSP, so nothing legitimate is lost).
pub fn web_factory(base: &str) -> SurfaceFactory {
    confined_factory(base, navigation_allowed)
}

/// A web view that may navigate only where `allowed(base, url)` says (the
/// artifacts' view, task 2908, passes its own rule).
pub(crate) fn confined_factory(base: &str, allowed: fn(&str, &str) -> bool) -> SurfaceFactory {
    use gpui::AppContext as _;
    let base = base.trim_end_matches('/').to_string();
    Rc::new(move |window, cx| {
        let base = base.clone();
        let (loaded, loads) = futures::channel::mpsc::unbounded();
        let builder = wry::WebViewBuilder::new()
            .with_url("about:blank")
            .with_navigation_handler(move |url| allowed(&base, &url))
            .with_on_page_load_handler(move |event, url| {
                if matches!(event, wry::PageLoadEvent::Finished) {
                    let _ = loaded.unbounded_send(url);
                }
            });
        let web = gpui_webview::WebView::build(builder, window, cx).map_err(|e| e.to_string())?;
        Ok(Box::new(Web(cx.new(|_| web), Some(loads), None)) as Box<dyn Surface>)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn board(id: i64, kind: &str, title: Option<&str>) -> Board {
        Board {
            id,
            kind: kind.into(),
            title: title.map(str::to_string),
            pinned_at: None,
        }
    }

    fn boards(ids: &[i64]) -> Vec<Board> {
        ids.iter().map(|&i| board(i, "markdown", None)).collect()
    }

    #[test]
    fn a_board_is_named_by_its_title_else_its_kind() {
        assert_eq!(name(&board(1, "html", Some(" Plan "))), "Plan");
        assert_eq!(name(&board(1, "html", Some("  "))), "html");
        assert_eq!(name(&board(1, "", None)), "board 1");
    }

    #[test]
    fn the_index_is_always_in_range_and_stepping_stops_at_the_ends() {
        assert_eq!(clamp(None, 0), None);
        assert_eq!(clamp(None, 3), Some(2));
        assert_eq!(clamp(Some(9), 3), Some(2));
        assert_eq!(step(None, -1, 3), Some(1));
        assert_eq!(step(Some(0), -1, 3), Some(0));
        assert_eq!(step(Some(2), 1, 3), Some(2));
        assert_eq!(step(Some(1), 1, 3), Some(2));
        assert_eq!(step(None, 1, 0), None);
    }

    #[test]
    fn a_push_replaces_what_is_showing_even_from_a_step_back() {
        let none = View::default();
        let v = view_for(&none, &boards(&[4, 7]));
        assert_eq!(
            v,
            View {
                index: Some(1),
                seen: Some(7)
            }
        );
        // The person steps back; a poll with nothing new leaves it there.
        let back = View {
            index: Some(0),
            seen: Some(7),
        };
        assert_eq!(view_for(&back, &boards(&[4, 7])), back);
        // A new board is the one being talked about.
        assert_eq!(
            view_for(&back, &boards(&[4, 7, 9])),
            View {
                index: Some(2),
                seen: Some(9)
            }
        );
        // The window slid: the held index is clamped, not blank.
        assert_eq!(
            view_for(
                &View {
                    index: Some(5),
                    seen: Some(9)
                },
                &boards(&[7, 9])
            )
            .index,
            Some(1)
        );
        // Ended or cleared: forgotten, so the next board is a push.
        assert_eq!(view_for(&back, &[]), View::default());
        // The max id is the newest whatever the order.
        assert_eq!(view_for(&none, &boards(&[9, 4])).index, Some(0));
    }

    #[test]
    fn the_label_counts_from_one_and_the_url_is_the_render_route() {
        let all = vec![board(1, "markdown", Some("Notes")), board(2, "html", None)];
        let v = View {
            index: Some(0),
            seen: Some(2),
        };
        assert_eq!(label(&all, &v), "1/2: Notes");
        assert_eq!(label(&all, &View::default()), "2/2: html");
        assert_eq!(label(&[], &View::default()), "No board");
        assert_eq!(shown(&all, &v).map(|b| b.id), Some(1));
        assert_eq!(
            render_url("http://127.0.0.1:7771/", 5),
            "http://127.0.0.1:7771/api/live/boards/5/render"
        );
    }

    #[test]
    fn navigation_is_confined_to_blank_pages_and_board_routes() {
        let base = "http://127.0.0.1:7771";
        let ok = |u: &str| navigation_allowed(base, u);
        assert!(ok("about:blank"));
        assert!(ok("about:srcdoc"));
        assert!(ok("http://127.0.0.1:7771/api/live/boards/5/render"));
        assert!(ok(
            "http://127.0.0.1:7771/api/live/boards/12/render?x=1#top"
        ));
        assert!(navigation_allowed(
            "http://127.0.0.1:7771/",
            "http://127.0.0.1:7771/api/live/boards/5/render"
        ));
        for bad in [
            "https://example.com/",
            "http://127.0.0.1:77711/api/live/boards/5/render",
            "http://127.0.0.1:7771.evil.com/api/live/boards/5/render",
            "http://127.0.0.1:7771@evil.com/api/live/boards/5/render",
            "http://127.0.0.1:7771/api/live/boards/../x",
            "http://127.0.0.1:7771/api/live/boards/5/../../../config",
            "http://127.0.0.1:7771/api/live/boards/5/%2e%2e/x",
            "http://127.0.0.1:7771/api/live/boards/5\\x",
            "http://127.0.0.1:7771/api/live/boards/abc/render",
            "http://127.0.0.1:7771/api/live/boards//render",
            "http://127.0.0.1:7771/api/live/boards/",
            "http://127.0.0.1:7771/api/live",
            "http://127.0.0.1:7771/api/tasks",
            "javascript:alert(1)",
            "data:text/html,hi",
            "file:///etc/passwd",
            "about:config",
            "",
        ] {
            assert!(!ok(bad), "{bad}");
        }
    }

    #[test]
    fn the_web_view_shows_only_on_live_with_a_board_and_no_overlay() {
        assert!(web_visible(true, true, false));
        assert!(!web_visible(false, true, false));
        assert!(!web_visible(true, false, false));
        assert!(!web_visible(true, true, true));
    }

    fn pinned(id: i64) -> Board {
        Board {
            pinned_at: Some("t".into()),
            ..board(id, "markdown", None)
        }
    }

    fn ids(boards: &[Board]) -> Vec<i64> {
        boards.iter().map(|b| b.id).collect()
    }

    #[test]
    fn the_count_and_the_markdown_kind() {
        let all = boards(&[1, 2, 3]);
        assert_eq!(count(&all, &View::default()), "3/3");
        assert_eq!(
            count(
                &all,
                &View {
                    index: Some(0),
                    seen: None
                }
            ),
            "1/3"
        );
        assert_eq!(count(&[], &View::default()), "");
        assert!(is_markdown(&board(1, "markdown", None)));
        assert!(!is_markdown(&board(1, "html", None)));
        assert!(!is_markdown(&board(1, "image", None)));
    }

    #[test]
    fn history_poll_and_pins_merge_by_id_oldest_first() {
        let history = History {
            boards: boards(&[9, 8]),
            pinned: vec![pinned(2)],
            has_more: true,
        };
        let mut poll = boards(&[8, 10]);
        // The poll's copy says pinned; the pinned list (authoritative) does not.
        poll[0].pinned_at = Some("stale".into());
        let merged = merge(&history, &poll);
        assert_eq!(ids(&merged), [2, 8, 9, 10]);
        assert_eq!(merged[0].pinned_at.as_deref(), Some("t"));
        assert_eq!(merged[1].pinned_at, None);
        // The cursor skips pinned-only rows.
        assert_eq!(older_cursor(&history, &poll), Some(8));
        assert_eq!(older_cursor(&History::default(), &[]), None);
        assert_eq!(history_path(None), "/api/live/boards?limit=10");
        assert_eq!(history_path(Some(8)), "/api/live/boards?limit=10&before=8");
    }

    #[test]
    fn pages_fold_like_the_web() {
        let loaded = History {
            boards: boards(&[20, 19, 5, 4]),
            pinned: vec![],
            has_more: false,
        };
        // A first page with more below keeps the older pages loaded before.
        let first = Page {
            boards: boards(&[21, 20]),
            pinned: vec![pinned(1)],
            has_more: true,
        };
        let h = fold_first_page(&loaded, first);
        assert_eq!(ids(&h.boards), [19, 5, 4, 21, 20]);
        assert_eq!(ids(&h.pinned), [1]);
        assert!(!h.has_more, "older pages loaded: their has_more stands");
        // One that says nothing older exists is the whole history.
        let whole = Page {
            boards: boards(&[21]),
            pinned: vec![],
            has_more: false,
        };
        assert_eq!(ids(&fold_first_page(&loaded, whole).boards), [21]);
        // An older page appends what is new.
        let older = Page {
            boards: boards(&[4, 3]),
            pinned: vec![],
            has_more: true,
        };
        let h = fold_older_page(&loaded, older);
        assert_eq!(ids(&h.boards), [20, 19, 5, 4, 3]);
        assert!(h.has_more);
    }

    #[test]
    fn a_page_prepending_rows_keeps_the_same_board_showing() {
        let prev = boards(&[5, 6, 7]);
        let next = boards(&[2, 3, 5, 6, 7]);
        let v = View {
            index: Some(1),
            seen: Some(7),
        };
        assert_eq!(retarget(&v, &prev, &next).index, Some(3));
        // Gone from the list: the view is left for view_for to clamp.
        assert_eq!(retarget(&v, &prev, &boards(&[1])), v);
    }

    #[test]
    fn zoom_steps_snap_through_100_and_stop_at_the_ends() {
        assert_eq!(step_zoom(1.0, 1), 1.25);
        assert_eq!(step_zoom(1.0, -1), 0.8);
        assert_eq!(step_zoom(0.9, 1), 1.0);
        assert_eq!(step_zoom(1.1, -1), 1.0);
        assert_eq!(step_zoom(MAX_ZOOM, 1), MAX_ZOOM);
        assert_eq!(step_zoom(MIN_ZOOM, -1), MIN_ZOOM);
        assert_eq!(clamp_zoom(f32::NAN), 1.0);
        assert_eq!(zoom_label(1.0), "100%");
        assert_eq!(zoom_label(1.25), "125%");
        assert_eq!(zoom_label(0.8), "80%");
    }
}
