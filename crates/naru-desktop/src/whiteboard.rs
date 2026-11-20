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
    /// What the screen draws in the board area; `None` for a surface with no
    /// drawing of its own (the tests').
    fn element(&self) -> Option<AnyElement>;
}

/// Makes the surface, on the main thread with the window to attach to.
pub type SurfaceFactory = Rc<dyn Fn(&mut Window, &mut App) -> Result<Box<dyn Surface>, String>>;

/// A `gpui-webview` web view attached to the window.
struct Web(gpui::Entity<gpui_webview::WebView>);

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

    fn element(&self) -> Option<AnyElement> {
        Some(gpui::IntoElement::into_any_element(self.0.clone()))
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
        let builder = wry::WebViewBuilder::new()
            .with_url("about:blank")
            .with_navigation_handler(move |url| allowed(&base, &url));
        let web = gpui_webview::WebView::build(builder, window, cx).map_err(|e| e.to_string())?;
        Ok(Box::new(Web(cx.new(|_| web))) as Box<dyn Surface>)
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
}
