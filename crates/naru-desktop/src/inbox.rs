//! The inbox screen (task 2895): the `inbox` route. Three views over one list
//! (New, Read, Archived, as `frontend/src/inboxFilter.ts` slices it), an item
//! that opens to its markdown body, and the triage actions on the open item:
//! archive or put back, assign to a project, delete.
//!
//! Reads are `Store::list_inbox_items(None)` (the call `naru inbox list`
//! makes); every write is the `Store` method the CLI's `inbox read`,
//! `archive`, `assign` and `delete` call, none of which has a side effect
//! outside it. As on the board, a write reloads the list itself and another
//! process's commit arrives as a `Changes`.
//!
//! Each row reads its item aloud (task 2994, [`crate::inbox_speech`]): play,
//! pending while it synthesises, stop, and once sounding rewind and pause;
//! the New view reads every unread item, oldest first. Hearing an item marks
//! it read, as the web's player does.

use crate::Main;
use crate::board::describe;
use crate::icons::Glyph;
use crate::inbox_speech::{self, DeckFactory, SourceFactory, Tape};
use crate::panels::tagged;
use crate::prefs::voice_audio::Event;
use crate::theme;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, BoxShadow, Context, FontWeight, InteractiveElement, IntoElement,
    ParentElement, Role, StatefulInteractiveElement, Styled, WeakEntity, Window, div, px, relative,
};
use gpui_component::ActiveTheme;
use gpui_component::text::TextView;
use naru::core::{InboxItem, InboxKind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const ROUTE: &str = "inbox";

/// How long an item has to stay open before it counts as read
/// (`READ_DWELL_MS` in the web Inbox): the dwell, not the click.
pub const READ_DWELL: Duration = Duration::from_secs(3);

/// The collapsed row's preview, in characters of the raw body.
const PREVIEW_CHARS: usize = 240;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    New,
    Read,
    Archived,
}

pub const VIEWS: [View; 3] = [View::New, View::Read, View::Archived];

impl View {
    pub fn as_str(self) -> &'static str {
        match self {
            View::New => "new",
            View::Read => "read",
            View::Archived => "archived",
        }
    }

    fn label(self) -> &'static str {
        match self {
            View::New => "New",
            View::Read => "Read",
            View::Archived => "Archived",
        }
    }
}

/// The view an item sits in: archived outranks read.
pub fn view_of(item: &InboxItem) -> View {
    if item.archived_at.is_some() {
        View::Archived
    } else if item.read_at.is_some() {
        View::Read
    } else {
        View::New
    }
}

/// The items `view` shows, in the store's order (newest first), plus the
/// open one and the one being read aloud wherever they now sit: the item the
/// person is reading or hearing stays on the view it was opened from until
/// they are done with it (the web Inbox's `held` exemption).
pub fn visible(
    items: &[InboxItem],
    view: View,
    open: Option<i64>,
    speaking: Option<i64>,
) -> Vec<&InboxItem> {
    items
        .iter()
        .filter(|i| view_of(i) == view || Some(i.id) == open || Some(i.id) == speaking)
        .collect()
}

/// `text`'s first `n` lines, `…` when cut: the row's 3-line clamp
/// (`.inbox-preview`'s `line-clamp: 3`), which gpui's `line_clamp` applies
/// only to wrapped lines, not to the body's own line breaks.
pub fn first_lines(text: &str, n: usize) -> String {
    let mut lines = text.lines();
    let mut out = lines.by_ref().take(n).collect::<Vec<_>>().join("\n");
    if lines.next().is_some() {
        out.push('…');
    }
    out
}

/// The first `PREVIEW_CHARS` characters of `body`, `…` when cut.
pub fn preview(body: &str) -> String {
    let mut out: String = body.chars().take(PREVIEW_CHARS).collect();
    if body.chars().nth(PREVIEW_CHARS).is_some() {
        out.push('…');
    }
    out
}

/// The item's origin line, `project · task name`, or `None` when it names
/// neither (`inboxOriginLabel` in `frontend/src/inboxOrigin.ts`).
pub fn origin(item: &InboxItem) -> Option<String> {
    let parts: Vec<&str> = [item.project_name.as_deref(), item.task_name.as_deref()]
        .into_iter()
        .flatten()
        .filter(|p| !p.is_empty())
        .collect();
    (!parts.is_empty()).then(|| parts.join(" · "))
}

/// The kind as the meta line words it (`inboxKindLabel`): `task summary`.
pub fn kind_label(kind: InboxKind) -> String {
    kind.as_str().replace('-', " ")
}

/// The muted line under the tabs (the web Inbox's per-view intro).
fn intro(view: View) -> &'static str {
    match view {
        View::New => {
            "Update requests agents send to the shared inbox, still unread. Assign each to a project to turn it into a backlog task there — or archive it to set it aside."
        }
        View::Read => "Items you have already read, still waiting to be triaged.",
        View::Archived => {
            "Items set aside without being triaged. Put one back to return it to the queue it came from."
        }
    }
}

/// What an empty view says (the web Inbox's empty lines).
fn empty(view: View) -> &'static str {
    match view {
        View::New => "Nothing new — the inbox is clear.",
        View::Read => "Nothing read and waiting.",
        View::Archived => "Nothing archived.",
    }
}

/// The item being read aloud.
struct Speaking {
    id: i64,
    /// Which press this is, so a stopped item's late events are dropped.
    seq: u64,
    stop: Arc<AtomicBool>,
    tape: Arc<Mutex<Tape>>,
    /// Its audio has started (the web's `speaking`): until then the button
    /// shows pending and there is no transport.
    sounding: bool,
}

/// Ends `s`: its deck goes quiet at once (paused) and its thread stops.
fn silence(s: &Speaking) {
    s.tape.lock().unwrap().set_paused(true);
    s.stop.store(true, Ordering::SeqCst);
}

/// What `Main` holds for the inbox screen.
pub struct Inbox {
    /// `None` until the first load answers.
    items: Option<Result<Vec<InboxItem>, String>>,
    view: View,
    /// The item opened to its body.
    open: Option<i64>,
    /// The open item's project picker is showing.
    assigning: bool,
    /// The last write's error.
    error: Option<String>,
    /// Bumped on every open, close and view change, so a dwell timer started
    /// for an earlier opening never marks anything.
    opening: u64,
    speaking: Option<Speaking>,
    /// The failure of the last press, with its item.
    speak_error: Option<(i64, String)>,
    /// The ids a "read all" run still has to speak (a snapshot at the
    /// press); empty when no run is going.
    queue: Vec<i64>,
    speak_seq: u64,
    deck: DeckFactory,
    source: SourceFactory,
}

impl Inbox {
    pub fn new() -> Self {
        Inbox {
            items: None,
            view: View::New,
            open: None,
            assigning: false,
            error: None,
            opening: 0,
            speaking: None,
            speak_error: None,
            queue: Vec::new(),
            speak_seq: 0,
            deck: Arc::new(inbox_speech::open_deck),
            source: inbox_speech::serve_source(crate::serve::base_url()),
        }
    }

    /// Silences what is sounding and ends any run (the web's `stopSpeaking`).
    pub(crate) fn stop_speaking(&mut self) {
        if let Some(s) = self.speaking.take() {
            silence(&s);
        }
        self.speak_error = None;
        self.queue.clear();
    }

    /// The item being read aloud and whether it is sounding yet.
    pub fn speaking(&self) -> Option<(i64, bool)> {
        self.speaking.as_ref().map(|s| (s.id, s.sounding))
    }

    /// Whether the item being read is paused.
    pub fn speech_paused(&self) -> bool {
        self.speaking
            .as_ref()
            .is_some_and(|s| s.tape.lock().unwrap().paused())
    }

    /// What a "read all" run still has to speak.
    pub fn speak_queue(&self) -> &[i64] {
        &self.queue
    }

    /// The last press's failure, with its item.
    pub fn speak_error(&self) -> Option<(i64, &str)> {
        self.speak_error.as_ref().map(|(id, e)| (*id, e.as_str()))
    }

    /// Closes the open item (leaving the screen or the view).
    pub(crate) fn close(&mut self) {
        self.open = None;
        self.assigning = false;
        self.error = None;
        self.opening += 1;
    }

    fn loaded(&self) -> &[InboxItem] {
        match &self.items {
            Some(Ok(items)) => items,
            _ => &[],
        }
    }

    /// How many items the list holds; `None` while loading or after a
    /// failed load.
    pub fn item_count(&self) -> Option<usize> {
        self.items.as_ref()?.as_ref().ok().map(Vec::len)
    }

    pub fn view(&self) -> View {
        self.view
    }

    pub fn open_item(&self) -> Option<i64> {
        self.open
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }
}

impl Default for Inbox {
    fn default() -> Self {
        Self::new()
    }
}

impl Main {
    /// Loads the inbox when it is the open screen.
    pub(crate) fn load_inbox(&mut self, window: &Window, cx: &mut Context<Self>) {
        // The header's badge counts on every screen.
        self.load_header(window, cx);
        if self.screen() != ROUTE {
            return;
        }
        let items = self.data.call(|store| store.list_inbox_items(None));
        cx.spawn_in(window, async move |this, cx| {
            let items = items.await.map_err(|e| e.to_string());
            this.update_in(cx, |this, window, cx| {
                // A failed read keeps the list already loaded (and logs it).
                this.inbox.items = Some(match (items, this.inbox.items.take()) {
                    (Err(e), Some(Ok(good))) => {
                        eprintln!("naru-desktop: inbox reload failed: {e}");
                        Ok(good)
                    }
                    (items, _) => items,
                });
                // An open item that is gone (deleted elsewhere) closes.
                if let (Some(id), Some(Ok(items))) = (this.inbox.open, &this.inbox.items)
                    && !items.iter().any(|i| i.id == id)
                {
                    this.inbox.close();
                }
                // The item being read is gone (assigned away or deleted): its
                // audio must not outlive its row, and a run moves on.
                if let (Some(id), Some(Ok(items))) = (
                    this.inbox.speaking.as_ref().map(|s| s.id),
                    &this.inbox.items,
                ) && !items.iter().any(|i| i.id == id)
                {
                    this.inbox_item_ended(id, window, cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn inbox_view(&mut self, view: View, cx: &mut Context<Self>) {
        self.inbox.view = view;
        self.inbox.close();
        // A run belongs to the New view; one item played alone stays.
        if view != View::New && !self.inbox.queue.is_empty() {
            self.inbox.stop_speaking();
        }
        cx.notify();
    }

    /// Starts reading item `id`, whatever was sounding before.
    fn start_speaking(&mut self, id: i64, window: &Window, cx: &mut Context<Self>) {
        use futures::StreamExt as _;
        if let Some(s) = self.inbox.speaking.take() {
            silence(&s);
        }
        self.inbox.speak_error = None;
        self.inbox.speak_seq += 1;
        let seq = self.inbox.speak_seq;
        let (stop, tape) = (
            Arc::new(AtomicBool::new(false)),
            Arc::new(Mutex::new(Tape::default())),
        );
        self.inbox.speaking = Some(Speaking {
            id,
            seq,
            stop: stop.clone(),
            tape: tape.clone(),
            sounding: false,
        });
        let (tx, mut rx) = futures::channel::mpsc::unbounded();
        inbox_speech::spawn(
            self.inbox.deck.clone(),
            (self.inbox.source)(id),
            tape,
            stop,
            move |e| {
                let _ = tx.unbounded_send(e);
            },
        );
        cx.spawn_in(window, async move |this, cx| {
            while let Some(event) = rx.next().await {
                let last = event != Event::Playing;
                if this
                    .update_in(cx, |this, window, cx| {
                        this.speech_event(seq, id, event, window, cx)
                    })
                    .is_err()
                    || last
                {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    fn speech_event(
        &mut self,
        seq: u64,
        id: i64,
        event: Event,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if self.inbox.speaking.as_ref().map(|s| s.seq) != Some(seq) {
            return;
        }
        match event {
            Event::Playing => {
                if let Some(s) = &mut self.inbox.speaking {
                    s.sounding = true;
                }
                // Hearing an item is the other way to read it.
                let unread = self
                    .inbox
                    .loaded()
                    .iter()
                    .any(|i| i.id == id && i.read_at.is_none());
                if unread {
                    self.inbox_write(
                        move |store| store.mark_inbox_item_read(id).map(drop),
                        false,
                        window,
                        cx,
                    );
                }
            }
            Event::Ended => self.inbox_item_ended(id, window, cx),
            Event::Failed(why) => {
                // A run cannot carry on past a synthesiser that just refused.
                self.inbox.stop_speaking();
                self.inbox.speak_error = Some((id, why));
            }
        }
        cx.notify();
    }

    /// The end of item `id`: the next one in the run, or silence.
    fn inbox_item_ended(&mut self, id: i64, window: &Window, cx: &mut Context<Self>) {
        if self.inbox.speaking.as_ref().map(|s| s.id) != Some(id) {
            return;
        }
        match inbox_speech::next_in_queue(&self.inbox.queue, id) {
            Some(next) => self.start_speaking(next, window, cx),
            None => self.inbox.stop_speaking(),
        }
        cx.notify();
    }

    /// A row's button: stops its item if it is the one being read, starts
    /// it otherwise; either way the press ends a run.
    fn toggle_speak(&mut self, id: i64, window: &Window, cx: &mut Context<Self>) {
        if self.inbox.speaking.as_ref().map(|s| s.id) == Some(id) {
            self.inbox.stop_speaking();
            cx.notify();
            return;
        }
        self.inbox.queue.clear();
        self.start_speaking(id, window, cx);
    }

    /// The New view's button: reads every unread item, oldest first, or
    /// stops the run going.
    fn toggle_read_all(&mut self, window: &Window, cx: &mut Context<Self>) {
        if !self.inbox.queue.is_empty() {
            self.inbox.stop_speaking();
            cx.notify();
            return;
        }
        let run = inbox_speech::read_all_queue(self.inbox.loaded());
        let Some(&first) = run.first() else {
            return;
        };
        self.inbox.queue = run;
        self.start_speaking(first, window, cx);
    }

    fn toggle_speech_pause(&mut self, cx: &mut Context<Self>) {
        if let Some(s) = &self.inbox.speaking {
            let mut tape = s.tape.lock().unwrap();
            let paused = tape.paused();
            tape.set_paused(!paused);
        }
        cx.notify();
    }

    fn rewind_speech(&mut self, cx: &mut Context<Self>) {
        if let Some(s) = &self.inbox.speaking {
            s.tape.lock().unwrap().rewind();
        }
        cx.notify();
    }

    /// Plays inbox speech through `deck` and asks for it with `source`
    /// instead of the output device and serve (the headless tests).
    pub fn set_inbox_speech(&mut self, deck: DeckFactory, source: SourceFactory) {
        self.inbox.deck = deck;
        self.inbox.source = source;
    }

    /// Opens item `id` (or closes it, when it is the open one). An unread
    /// item still open after [`READ_DWELL`] is marked read.
    fn toggle_inbox_item(&mut self, id: i64, window: &Window, cx: &mut Context<Self>) {
        let was_open = self.inbox.open == Some(id);
        self.inbox.close();
        cx.notify();
        if was_open {
            return;
        }
        self.inbox.open = Some(id);
        let opening = self.inbox.opening;
        cx.notify();
        let unread = self
            .inbox
            .loaded()
            .iter()
            .any(|i| i.id == id && i.read_at.is_none());
        if !unread {
            return;
        }
        let dwell = cx.background_executor().timer(READ_DWELL);
        cx.spawn_in(window, async move |this, cx| {
            dwell.await;
            this.update_in(cx, |this, window, cx| {
                if this.inbox.opening == opening {
                    // Ambient: a failed mark says nothing; the next open retries.
                    this.inbox_write(
                        move |store| store.mark_inbox_item_read(id).map(drop),
                        false,
                        window,
                        cx,
                    );
                }
            })
            .ok();
        })
        .detach();
    }

    /// Runs `write` on the data thread, then reloads; `report` shows a
    /// failure in the screen, and success closes the open item (the item has
    /// been triaged away).
    fn inbox_write(
        &mut self,
        write: impl FnOnce(&mut naru::core::Store) -> naru::core::Result<()> + Send + 'static,
        report: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let written = self.data.call(write);
        cx.spawn_in(window, async move |this, cx| {
            let written = written.await;
            this.update_in(cx, |this, window, cx| {
                match written {
                    Err(e) if report => this.inbox.error = Some(describe(&e)),
                    Err(e) => eprintln!("naru-desktop: inbox read mark failed: {e}"),
                    Ok(()) if report => this.inbox.close(),
                    Ok(()) => {}
                }
                this.load_inbox(window, cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn archive_inbox_item(
        &mut self,
        id: i64,
        archived: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.inbox_write(
            move |store| {
                store
                    .set_inbox_item_archived(id, archived, None, None)
                    .map(drop)
            },
            true,
            window,
            cx,
        );
    }

    fn assign_inbox_item(
        &mut self,
        id: i64,
        project: i64,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.inbox_write(
            move |store| store.assign_inbox_item(id, project).map(drop),
            true,
            window,
            cx,
        );
    }

    fn delete_inbox_item(&mut self, id: i64, window: &Window, cx: &mut Context<Self>) {
        self.inbox_write(
            move |store| store.delete_inbox_item(id).map(drop),
            true,
            window,
            cx,
        );
    }

    fn toggle_assigning(&mut self, cx: &mut Context<Self>) {
        self.inbox.assigning = !self.inbox.assigning;
        cx.notify();
    }

    /// The inbox screen's state.
    pub fn inbox(&self) -> &Inbox {
        &self.inbox
    }
}

/// A small tagged button.
pub(crate) fn button(id: String, label: &str, cx: &App) -> gpui::Stateful<gpui::Div> {
    theme::button(tagged(id, label.to_string()), false, true, cx).child(label.to_string())
}

/// [`button`] showing the web's glyph instead of the word (task 2988): `label`
/// stays its accessible label, `title` (the web's) its tooltip.
pub(crate) fn icon_button(
    id: &str,
    label: &str,
    title: &str,
    glyph: crate::icons::Glyph,
    cx: &App,
) -> gpui::Stateful<gpui::Div> {
    theme::button(
        crate::panels::tip(tagged(id.to_string(), label.to_string()), title.to_string()),
        false,
        true,
        cx,
    )
    .child(glyph.icon(16.))
}

/// The inbox screen, or `None` on any other screen.
pub fn render(main: &WeakEntity<Main>, state: &Main, cx: &App) -> Option<AnyElement> {
    if state.screen() != ROUTE {
        return None;
    }
    let inbox = &state.inbox;
    let theme = cx.theme();
    let p = theme::palette(cx);
    let items = inbox.loaded();
    // `.tabs button`: muted on the button fill with a `--border` outline; the
    // active one `--cyan` with a cyan outline and an 8px `--cyan-dim` glow.
    let tabs = VIEWS.iter().map(|&view| {
        let main = main.clone();
        let on = inbox.view == view;
        let label = view.label();
        let tab = theme::button(
            tagged(format!("inbox-tab-{}", view.as_str()), label.to_string()),
            false,
            true,
            cx,
        )
        .text_color(if on { p.cyan } else { p.muted })
        .border_color(if on { p.cyan } else { p.border })
        .on_click(move |_, _, cx| {
            main.update(cx, |m, cx| m.inbox_view(view, cx)).ok();
        })
        .child(label);
        // The active glow rides on a wrapper: an element takes one `hover`
        // (the button's), which would otherwise swap the glow out.
        div()
            .rounded(theme::tokens::RADIUS_SM)
            .when(on, |d| d.shadow(vec![glow(p.cyan_dim, 8.)]))
            .child(tab)
    });
    let body = match &inbox.items {
        None => div()
            .text_color(p.muted)
            .child("Loading…")
            .into_any_element(),
        Some(Err(e)) => div()
            .text_color(p.red)
            .child(format!("Could not load the inbox: {e}"))
            .into_any_element(),
        Some(Ok(_)) => {
            let speaking = inbox.speaking.as_ref().map(|s| s.id);
            let shown = visible(items, inbox.view, inbox.open, speaking);
            if shown.is_empty() {
                div()
                    .text_color(p.muted)
                    .child(empty(inbox.view))
                    .into_any_element()
            } else {
                let rows = shown
                    .into_iter()
                    .map(|item| row(main, state, item, cx))
                    .collect::<Vec<_>>();
                div()
                    .id("inbox-list")
                    .flex_1()
                    .min_h(px(0.))
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap(theme::tokens::SPACE_0_5)
                    .children(rows)
                    .into_any_element()
            }
        }
    };
    Some(
        tagged("inbox".to_string(), "Inbox")
            .role(Role::Group)
            .flex_1()
            .min_h(px(0.))
            .flex()
            .flex_col()
            .gap(theme::tokens::SPACE_1)
            .child(div().flex().flex_wrap().gap_1().children(tabs))
            .child(div().text_color(p.muted).child(intro(inbox.view)))
            .when_some(read_all(main, inbox, cx), |d, b| d.child(b))
            .when_some(inbox.error.clone(), |d, error| {
                d.child(
                    tagged("inbox-error".to_string(), error.clone())
                        .role(Role::Label)
                        .text_color(theme.danger)
                        .child(error),
                )
            })
            .child(body)
            .into_any_element(),
    )
}

/// A `0 0 <blur> <color>` box-shadow.
fn glow(color: gpui::Hsla, blur: f32) -> BoxShadow {
    let mut s = BoxShadow::new(px(0.), px(0.), color);
    s.blur_radius = px(blur);
    s
}

fn row(main: &WeakEntity<Main>, state: &Main, item: &InboxItem, cx: &App) -> AnyElement {
    let p = theme::palette(cx);
    let id = item.id;
    let open = state.inbox.open == Some(id);
    let unread = item.read_at.is_none() && item.archived_at.is_none();
    let archived_line = item.archived_at.as_ref().map(|_| {
        let mut parts = vec!["archived".to_string()];
        if let Some(outcome) = item.archive_outcome {
            parts.push(outcome.as_str().to_string());
        }
        if let Some(task) = item.converted_task_id {
            parts.push(format!("became task #{task}"));
        }
        if let Some(reason) = &item.archive_reason {
            parts.push(reason.clone());
        }
        parts.join(" · ")
    });
    // `.inbox-kind-*`: the kind's tint over `--panel`, and its word in the
    // meta line at full strength.
    let (tint, kind_colour) = match item.kind {
        InboxKind::TaskSummary => (p.green.opacity(0.08), p.green),
        InboxKind::ChangeRequest => (p.violet_dim, p.violet),
    };
    // The meta line: kind · from author · sent … · unread (in `--cyan`).
    let meta = div()
        .flex()
        .flex_wrap()
        .text_color(p.muted)
        .child(div().text_color(kind_colour).child(kind_label(item.kind)))
        .child(" · ")
        .when_some(item.author.clone(), |d, author| {
            d.child(format!("from {author} · "))
        })
        .child(format!("sent {}", item.created_at))
        .when(unread, |d| {
            d.child(div().text_color(p.cyan).child(" · unread"))
        });
    let toggle = main.clone();
    // `.inbox-item-row`: the disclosure, then the origin, preview and meta.
    let header = tagged(format!("inbox-item-{id}"), preview(&item.body))
        .flex()
        .items_start()
        .gap(theme::tokens::SPACE_0_5)
        .cursor_pointer()
        .on_click(move |_, window, cx| {
            toggle
                .update(cx, |m, cx| m.toggle_inbox_item(id, window, cx))
                .ok();
        })
        .child(
            div()
                .flex_none()
                .px(theme::tokens::SPACE_0_35)
                .rounded(theme::tokens::RADIUS_SM)
                .bg(p.button)
                .text_color(p.cyan)
                .line_height(relative(1.4))
                .child(if open { "▾" } else { "▸" }),
        )
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .flex()
                .flex_col()
                .gap(theme::tokens::SPACE_0_5)
                .when_some(origin(item), |d, origin| {
                    d.child(
                        div()
                            .text_size(px(12.8))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.muted)
                            .child(origin),
                    )
                })
                .when(!open, |d| {
                    d.child(
                        div()
                            .line_clamp(3)
                            .when(unread, |d| d.font_weight(FontWeight::SEMIBOLD))
                            .child(first_lines(&preview(&item.body), 3)),
                    )
                })
                .child(meta)
                .when_some(archived_line, |d, line| {
                    d.child(div().text_color(p.muted).child(line))
                })
                .when_some(
                    state
                        .inbox
                        .speak_error
                        .as_ref()
                        .filter(|(at, _)| *at == id)
                        .map(|(_, e)| e.clone()),
                    |d, error| {
                        d.child(
                            tagged("inbox-speak-error".to_string(), error.clone())
                                .role(Role::Label)
                                .text_color(p.red)
                                .child(error),
                        )
                    },
                ),
        );
    // `.card-list li` + `.inbox-item`: the tinted card, `--r-md`, no outline
    // until hover (`--border-bright` and a 10px cyan .1 glow); unread carries
    // the 3px `--cyan` left edge.
    let rest: Vec<BoxShadow> = unread
        .then(|| BoxShadow::new(px(3.), px(0.), p.cyan).inset())
        .into_iter()
        .collect();
    let mut hovered = rest.clone();
    hovered.push(glow(p.cyan.opacity(0.1), 10.));
    let border_bright = p.border_bright;
    div()
        .id(("inbox-row", id as u64))
        .flex()
        .flex_col()
        .gap(theme::tokens::SPACE_0_5)
        .py(theme::tokens::SPACE_0_5)
        .px(theme::tokens::SPACE_0_75)
        .rounded(theme::tokens::RADIUS_MD)
        .border_1()
        .border_color(gpui::transparent_black())
        .bg(p.panel.blend(tint))
        .shadow(rest)
        .hover(move |s| s.border_color(border_bright).shadow(hovered))
        // `.inbox-item-row`: the header, then the playback, which rides on
        // the row open or not (hearing an item is how you triage it).
        .child(
            div()
                .flex()
                .items_start()
                .gap(theme::tokens::SPACE_0_5)
                .child(header.flex_1().min_w(px(0.)))
                .child(playback(main, &state.inbox, id, cx)),
        )
        .when(open, |d| d.child(opened(main, state, item, cx)))
        .into_any_element()
}

/// A row's `.inbox-playback`: play / pending / stop, then rewind and pause
/// once the item is sounding (`InboxView.tsx`'s labels and titles).
fn playback(main: &WeakEntity<Main>, inbox: &Inbox, id: i64, cx: &App) -> AnyElement {
    let speaking = inbox.speaking.as_ref().filter(|s| s.id == id);
    let (label, glyph) = match speaking {
        None => ("read this item aloud", Glyph::WfPlay),
        Some(s) if s.sounding => ("stop reading this item", Glyph::TransportStop),
        Some(_) => ("stop reading this item", Glyph::TransportPending),
    };
    let toggle = main.clone();
    let mut row = div().flex_none().flex().items_center().gap(px(4.)).child(
        icon_button(&format!("inbox-speak-{id}"), label, label, glyph, cx).on_click(
            move |_, window, cx| {
                toggle
                    .update(cx, |m, cx| m.toggle_speak(id, window, cx))
                    .ok();
            },
        ),
    );
    if speaking.is_some_and(|s| s.sounding) {
        let (rewind, pause) = (main.clone(), main.clone());
        let back = format!("go back {} seconds", inbox_speech::REWIND_STEP_SECS);
        let paused = inbox.speech_paused();
        let hold = if paused {
            "resume reading"
        } else {
            "pause reading"
        };
        row = row
            .child(
                icon_button("inbox-rewind", &back, &back, Glyph::TransportRewind, cx).on_click(
                    move |_, _, cx| {
                        rewind.update(cx, |m, cx| m.rewind_speech(cx)).ok();
                    },
                ),
            )
            .child(
                icon_button(
                    "inbox-pause",
                    hold,
                    hold,
                    if paused {
                        Glyph::WfPlay
                    } else {
                        Glyph::TransportPause
                    },
                    cx,
                )
                .on_click(move |_, _, cx| {
                    pause.update(cx, |m, cx| m.toggle_speech_pause(cx)).ok();
                }),
            );
    }
    row.into_any_element()
}

/// The New view's `.inbox-readall` button, while there is a run going or
/// something unread to read.
fn read_all(main: &WeakEntity<Main>, inbox: &Inbox, cx: &App) -> Option<AnyElement> {
    let running = !inbox.queue.is_empty();
    if inbox.view != View::New
        || !(running || !inbox_speech::read_all_queue(inbox.loaded()).is_empty())
    {
        return None;
    }
    let (label, word, glyph) = if running {
        (
            "stop reading the inbox",
            "stop reading",
            Glyph::TransportStop,
        )
    } else {
        (
            "read every new item aloud, oldest first",
            "read all aloud",
            Glyph::WfPlay,
        )
    };
    let main = main.clone();
    Some(
        div()
            .flex()
            .child(
                theme::button(
                    crate::panels::tip(
                        tagged("inbox-readall".to_string(), label.to_string()),
                        label.to_string(),
                    ),
                    false,
                    true,
                    cx,
                )
                .flex()
                .items_center()
                .gap(px(6.))
                .on_click(move |_, window, cx| {
                    main.update(cx, |m, cx| m.toggle_read_all(window, cx)).ok();
                })
                .child(glyph.icon(14.))
                .child(word),
            )
            .into_any_element(),
    )
}

/// The open item's body and its actions.
fn opened(main: &WeakEntity<Main>, state: &Main, item: &InboxItem, cx: &App) -> AnyElement {
    let id = item.id;
    let archived = item.archived_at.is_some();
    let (archive, assign, delete) = (main.clone(), main.clone(), main.clone());
    let picker = state.inbox.assigning.then(|| {
        let rows = state.project_list().iter().map(|p| {
            let (main, project) = (main.clone(), p.id);
            button(format!("inbox-assign-{project}"), &p.name, cx).on_click(move |_, window, cx| {
                main.update(cx, |m, cx| m.assign_inbox_item(id, project, window, cx))
                    .ok();
            })
        });
        div()
            .id("inbox-assign-list")
            .max_h(px(200.))
            .overflow_y_scroll()
            .flex()
            .flex_wrap()
            .gap_1()
            .children(rows)
    });
    div()
        .flex()
        .flex_col()
        .gap_2()
        .child(div().debug_selector(|| "inbox-body".to_string()).child(
            TextView::markdown(("inbox-body", id as u64), item.body.clone()).selectable(true),
        ))
        .child(
            div()
                .flex()
                .gap_1()
                .child(
                    button(
                        "inbox-archive".to_string(),
                        if archived { "Put back" } else { "Archive" },
                        cx,
                    )
                    .on_click(move |_, window, cx| {
                        archive
                            .update(cx, |m, cx| m.archive_inbox_item(id, !archived, window, cx))
                            .ok();
                    }),
                )
                .when(item.converted_task_id.is_none(), |d| {
                    d.child(
                        button("inbox-assign".to_string(), "Assign to…", cx).on_click(
                            move |_, _, cx| {
                                assign.update(cx, |m, cx| m.toggle_assigning(cx)).ok();
                            },
                        ),
                    )
                })
                .child(button("inbox-delete".to_string(), "Delete", cx).on_click(
                    move |_, window, cx| {
                        delete
                            .update(cx, |m, cx| m.delete_inbox_item(id, window, cx))
                            .ok();
                    },
                )),
        )
        .children(picker)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: i64, read: bool, archived: bool) -> InboxItem {
        InboxItem {
            id,
            project_id: None,
            author: None,
            body: format!("item {id}"),
            kind: InboxKind::ChangeRequest,
            created_at: "2026-01-01 00:00:00".into(),
            updated_at: "2026-01-01 00:00:00".into(),
            read_at: read.then(|| "2026-01-01 00:00:01".into()),
            archived_at: archived.then(|| "2026-01-01 00:00:02".into()),
            archive_reason: None,
            archive_outcome: None,
            converted_task_id: None,
            task_id: None,
            task_name: None,
            project_name: None,
        }
    }

    fn ids(items: Vec<&InboxItem>) -> Vec<i64> {
        items.iter().map(|i| i.id).collect()
    }

    #[test]
    fn archived_outranks_read_and_each_item_has_one_view() {
        let items = vec![
            item(4, false, false),
            item(3, true, false),
            item(2, false, true),
            item(1, true, true),
        ];
        assert_eq!(ids(visible(&items, View::New, None, None)), [4]);
        assert_eq!(ids(visible(&items, View::Read, None, None)), [3]);
        assert_eq!(ids(visible(&items, View::Archived, None, None)), [2, 1]);
    }

    #[test]
    fn the_open_item_stays_on_the_view_it_was_opened_from() {
        // Item 2 was opened from New and has since been read.
        let items = vec![item(3, false, false), item(2, true, false)];
        assert_eq!(ids(visible(&items, View::New, Some(2), None)), [3, 2]);
        assert_eq!(ids(visible(&items, View::New, None, None)), [3]);
        // …and so does the one being heard (it is read once it sounds).
        assert_eq!(ids(visible(&items, View::New, None, Some(2))), [3, 2]);
    }

    #[test]
    fn preview_cuts_long_bodies_on_a_char_boundary() {
        assert_eq!(preview("short"), "short");
        let long = "é".repeat(PREVIEW_CHARS + 5);
        let cut = preview(&long);
        assert_eq!(cut.chars().count(), PREVIEW_CHARS + 1);
        assert!(cut.ends_with('…'));
        assert_eq!(
            preview(&"x".repeat(PREVIEW_CHARS)).chars().count(),
            PREVIEW_CHARS
        );
    }

    #[test]
    fn origin_names_the_task_and_its_project_or_nothing() {
        let mut i = item(1, false, false);
        assert_eq!(origin(&i), None);
        i.task_id = Some(7);
        i.task_name = Some("fix it".into());
        assert_eq!(origin(&i).as_deref(), Some("fix it"));
        i.project_name = Some("naru".into());
        assert_eq!(origin(&i).as_deref(), Some("naru · fix it"));
        i.task_name = Some(String::new());
        assert_eq!(origin(&i).as_deref(), Some("naru"));
    }

    #[test]
    fn the_preview_keeps_three_lines() {
        assert_eq!(first_lines("a\n\n- b\n- c", 3), "a\n\n- b…");
        assert_eq!(first_lines("a\nb\nc", 3), "a\nb\nc");
        assert_eq!(first_lines("one line", 3), "one line");
    }

    #[test]
    fn the_kind_reads_as_the_web_words_it() {
        assert_eq!(kind_label(InboxKind::TaskSummary), "task summary");
        assert_eq!(kind_label(InboxKind::ChangeRequest), "change request");
    }
}
