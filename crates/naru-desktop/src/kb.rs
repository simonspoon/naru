//! The knowledge base screen (tasks 2895, 2995): the `kb` route, the web's
//! front page (`frontend/src/pages/KbView.tsx`) in its order: the stats row
//! (notes, added or updated this week, the automatic lookup's hit rate), the
//! Ask box, the Topics panel (freshness legend, bubble map, chips and the
//! picked topic's notes), then Recent notes beside the duplicates to merge;
//! and a note's page: its title, topic, tags, sessions and its markdown body.
//! The pure parts (bubble layout, stats) are `kb_front.rs`.
//!
//! Reads are `core::kb::list`, `core::kb::show`, `core::kb::dupes` and
//! `core::kb_lookup::usage` over `core::kb::kb_dir()` (the calls `naru kb
//! list` / `show` / `dupes` / `usage` make), off the main thread. Ask is
//! `core::kb::ask_with` over `llm::complete_structured` exactly as `naru kb
//! ask` and `POST /api/kb/ask` call it (the store's prompts, the `kb` spawn
//! template, haiku, 120 s), off the main thread; Merge is `core::kb::merge`,
//! armed in place first. The kb is files, not the db, so a `Changes` does not
//! reload it; opening the screen, or the Refresh button, does. The web has no
//! add either, so there is none here.
//!
//! A note's headings are drawn by this screen, not inside the markdown view,
//! so each is an element with its own accessibility node (role heading,
//! label = its text) a live check can read; the text between them is
//! gpui-component's markdown view.

use crate::Main;
use crate::kb_front::{
    Bounds, Bubble, Freshness, TopicStat, Usage, bubble_bounds, hit_rate, label_size, pack_bubbles,
    recent_notes, topic_stats,
};
use crate::panels::tagged;
use crate::theme;
use gpui::SharedString;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, BoxShadow, Context, Entity, FontWeight, Hsla,
    InteractiveElement, IntoElement, ParentElement, Role, StatefulInteractiveElement, Styled,
    Subscription, WeakEntity, Window, div, px, relative,
};
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::text::TextView;
use naru::core::kb::{self, Answer, Cluster, ListedNote, Note};
use naru::core::{config, kb_lookup, library, llm};
use std::collections::HashMap;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// The window `naru kb usage` reads for the hit-rate card.
const USAGE_DAYS: u32 = 28;
/// `recentNotes`' limit on the Recent notes list.
const RECENT_LIMIT: usize = 10;

pub const ROUTE: &str = "kb";

/// A note body cut at its headings.
#[derive(Debug, PartialEq)]
pub enum Block {
    Heading { level: u8, text: String },
    Markdown(String),
}

/// An ATX heading line (`## Text ##`, up to three spaces of indent), as
/// `(level, text)`.
fn heading(line: &str) -> Option<(u8, String)> {
    let indent = line.len() - line.trim_start_matches(' ').len();
    if indent > 3 {
        return None;
    }
    let rest = &line[indent..];
    let level = rest.bytes().take_while(|&b| b == b'#').count();
    if !(1..=6).contains(&level) {
        return None;
    }
    let after = &rest[level..];
    if !after.is_empty() && !after.starts_with([' ', '\t']) {
        return None;
    }
    // A closing run of `#` goes when a space precedes it (or it is all).
    let text = after.trim();
    let stripped = text.trim_end_matches('#');
    let text = if stripped.is_empty() || stripped.ends_with([' ', '\t']) {
        stripped.trim_end()
    } else {
        text
    };
    // Drawn as plain text: code and emphasis markers go.
    let text: String = text.chars().filter(|c| !matches!(c, '`' | '*')).collect();
    Some((level as u8, text))
}

/// A code fence line (up to three spaces of indent, then three or more of
/// one of ` or ~), as `(char, run length, what follows)`. A backtick
/// fence's info string may not hold a backtick.
fn fence(line: &str) -> Option<(char, usize, &str)> {
    let indent = line.len() - line.trim_start_matches(' ').len();
    if indent > 3 {
        return None;
    }
    let rest = &line[indent..];
    let c = rest.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let run = rest.len() - rest.trim_start_matches(c).len();
    let after = &rest[run..];
    (run >= 3 && !(c == '`' && after.contains('`'))).then_some((c, run, after))
}

/// `body` as headings and the markdown between them. Lines inside a fenced
/// code block are never headings; the block closes only on a fence of the
/// same character, at least as long, with nothing after it (CommonMark).
/// Blank-only stretches are dropped.
pub fn blocks(body: &str) -> Vec<Block> {
    let mut out = Vec::new();
    let mut text = String::new();
    let mut open: Option<(char, usize)> = None;
    let flush = |text: &mut String, out: &mut Vec<Block>| {
        if !text.trim().is_empty() {
            out.push(Block::Markdown(text.trim_end().to_string()));
        }
        text.clear();
    };
    for line in body.lines() {
        match (open, fence(line)) {
            (Some((c, n)), Some((d, m, after))) if c == d && m >= n && after.trim().is_empty() => {
                open = None
            }
            (Some(_), _) => {}
            (None, Some((c, n, _))) => open = Some((c, n)),
            (None, None) => {
                if let Some((level, heading)) = heading(line) {
                    flush(&mut text, &mut out);
                    out.push(Block::Heading {
                        level,
                        text: heading,
                    });
                    continue;
                }
            }
        }
        text.push_str(line);
        text.push('\n');
    }
    flush(&mut text, &mut out);
    out
}

/// The notes the list shows: `topic`'s (all with `None`), newest `updated`
/// first, ties by path.
pub fn shown<'a>(notes: &'a [ListedNote], topic: Option<&str>) -> Vec<&'a ListedNote> {
    let mut out: Vec<&ListedNote> = notes
        .iter()
        .filter(|n| topic.is_none_or(|t| n.info.topic == t))
        .collect();
    out.sort_by(|a, b| {
        b.info
            .updated
            .cmp(&a.info.updated)
            .then_with(|| crate::kb_front::locale_cmp(&a.info.path, &b.info.path))
    });
    out
}

/// Unix seconds of a note's `updated` (an ISO timestamp, or a bare
/// `YYYY-MM-DD` read as UTC midnight, as `Date.parse` does); `None` when it
/// is neither.
pub(crate) fn updated_unix(updated: &str) -> Option<i64> {
    crate::cc::parse_iso_unix(updated).or_else(|| {
        (updated.len() == 10)
            .then(|| crate::cc::parse_iso_unix(&format!("{updated}T00:00:00Z")))
            .flatten()
    })
}

/// How many notes were added or updated in the 7 days before `now`
/// (`updatedThisWeek` in `frontend/src/kbFront.ts`).
pub fn updated_this_week(notes: &[ListedNote], now: i64) -> usize {
    notes
        .iter()
        .filter(|n| updated_unix(&n.info.updated).is_some_and(|t| now - t <= 7 * 86_400))
        .count()
}

/// The Ask box's state.
#[derive(Default)]
struct Ask {
    /// Made on the first visit (it needs a window).
    input: Option<Entity<InputState>>,
    subs: Vec<Subscription>,
    asking: bool,
    result: Option<Result<Answer, String>>,
    /// The Raw JSON toggle; closed for each new answer.
    raw_open: bool,
}

/// A duplicate cluster's identity: its sorted paths (the web's React key).
fn cluster_key(c: &Cluster) -> String {
    let mut paths: Vec<&str> = c.notes.iter().map(|n| n.path.as_str()).collect();
    paths.sort_unstable();
    paths.join("|")
}

/// What `Main` holds for the knowledge base screen.
pub struct Kb {
    /// `None` until the first load answers.
    notes: Option<Result<Vec<ListedNote>, String>>,
    topic: Option<String>,
    /// The open note's path and, once read, the note.
    note: Option<(String, Option<Result<Note, String>>)>,
    /// The lookup hit rate's counts; `None` until read.
    usage: Option<Usage>,
    /// The duplicate clusters; `None` until the first look answers.
    dupes: Option<Result<Vec<Cluster>, String>>,
    ask: Ask,
    /// The note each cluster keeps, by [`cluster_key`]; the first when absent.
    keep: HashMap<String, String>,
    /// The cluster whose Merge is armed.
    armed: Option<String>,
    merging: bool,
    /// A merge's error and the cluster it belongs to.
    merge_error: Option<(String, String)>,
    /// Bumped by each [`Main::load_kb`]; a load that answers under an older
    /// one is dropped, so a slow Refresh cannot undo a merge's reload.
    load_gen: u64,
}

impl Kb {
    pub fn new() -> Self {
        Kb {
            notes: None,
            topic: None,
            note: None,
            usage: None,
            dupes: None,
            ask: Ask::default(),
            keep: HashMap::new(),
            armed: None,
            merging: false,
            merge_error: None,
            load_gen: 0,
        }
    }

    /// How many notes the list holds; `None` while loading or after a
    /// failed load.
    pub fn note_count(&self) -> Option<usize> {
        self.notes.as_ref()?.as_ref().ok().map(Vec::len)
    }

    /// The open note's path.
    pub fn open_note(&self) -> Option<&str> {
        self.note.as_ref().map(|(p, _)| p.as_str())
    }

    /// Whether the open note has been read.
    pub fn note_loaded(&self) -> bool {
        matches!(self.note, Some((_, Some(_))))
    }

    /// Whether the duplicate look has answered.
    pub fn dupes_loaded(&self) -> bool {
        self.dupes.is_some()
    }

    /// Whether the lookup usage has been read.
    pub fn usage_loaded(&self) -> bool {
        self.usage.is_some()
    }

    /// The hit-rate card's value and label.
    pub fn hit_card(&self) -> (String, String) {
        hit_card(self.usage.as_ref())
    }

    /// Whether the last Ask has answered (an answer or an error).
    pub fn answered(&self) -> bool {
        self.ask.result.is_some()
    }

    /// The topic whose notes are shown: the pick, while it still has notes
    /// (a merge can empty it, and it then reads as no pick).
    fn picked(&self) -> Option<&str> {
        let notes = self.notes.as_ref()?.as_ref().ok()?;
        let topic = self.topic.as_deref()?;
        notes.iter().any(|n| n.info.topic == topic).then_some(topic)
    }
}

impl Default for Kb {
    fn default() -> Self {
        Self::new()
    }
}

/// The answer's call, as `naru kb ask` makes it (`prompts` from the store).
fn ask_call(question: &str, prompts: &config::Prompts) -> Result<Answer, String> {
    let dir = config::workspace_dir().to_string_lossy().into_owned();
    kb::ask_with(&kb::kb_dir(), question, &mut |prompt, schema| {
        llm::complete_structured(
            config::KB,
            None,
            "naru kb ask",
            prompt,
            schema,
            Some(kb::MODEL),
            prompts,
            &dir,
            Duration::from_secs(120),
        )
    })
    .map_err(|e| e.to_string())
}

impl Main {
    /// Reads the notes, the lookup usage and the duplicates when the kb is
    /// the open screen.
    pub(crate) fn load_kb(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.screen() != ROUTE {
            return;
        }
        self.kb.load_gen += 1;
        let load = self.kb.load_gen;
        let notes = cx
            .background_executor()
            .spawn(async { kb::list(&kb::kb_dir(), None, None).map_err(|e| e.to_string()) });
        let usage = cx
            .background_executor()
            .spawn(async { Usage::from_value(&kb_lookup::usage(&kb::kb_dir(), USAGE_DAYS)) });
        let dupes = cx.background_executor().spawn(async {
            kb::dupes(&kb::kb_dir(), kb::DUPES_THRESHOLD).map_err(|e| e.to_string())
        });
        cx.spawn_in(window, async move |this, cx| {
            let notes = notes.await;
            this.update(cx, |this, cx| {
                if this.kb.load_gen != load {
                    return;
                }
                this.kb.notes = Some(match (notes, this.kb.notes.take()) {
                    (Err(e), Some(Ok(good))) => {
                        eprintln!("naru-desktop: kb reload failed: {e}");
                        Ok(good)
                    }
                    (notes, _) => notes,
                });
                // A pick whose notes are gone (a merge emptied it) is no pick.
                if this.kb.topic.is_some() && this.kb.picked().is_none() {
                    this.kb.topic = None;
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.spawn_in(window, async move |this, cx| {
            let usage = usage.await;
            this.update(cx, |this, cx| {
                if this.kb.load_gen != load {
                    return;
                }
                this.kb.usage = Some(usage);
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.spawn_in(window, async move |this, cx| {
            let dupes = dupes.await;
            this.update(cx, |this, cx| {
                if this.kb.load_gen != load {
                    return;
                }
                this.kb.dupes = Some(match (dupes, this.kb.dupes.take()) {
                    (Err(e), Some(Ok(good))) => {
                        eprintln!("naru-desktop: kb dupes reload failed: {e}");
                        Ok(good)
                    }
                    (dupes, _) => dupes,
                });
                cx.notify();
            })
            .ok();
        })
        .detach();
        if let Some((path, _)) = &self.kb.note {
            self.open_kb_note(path.clone(), window, cx);
        }
    }

    /// The Ask box's input (made once, at start); Enter submits.
    pub(crate) fn make_ask_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Ask the knowledge base…"));
        let sub = cx.subscribe_in(
            &input,
            window,
            |this, _, e: &InputEvent, window, cx| match e {
                InputEvent::PressEnter { .. } => this.ask_kb(window, cx),
                InputEvent::Change => cx.notify(),
                _ => {}
            },
        );
        self.kb.ask.input = Some(input);
        self.kb.ask.subs.push(sub);
    }

    /// Asks the typed question: `naru kb ask`'s call, off the main thread.
    fn ask_kb(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(input) = self.kb.ask.input.clone() else {
            return;
        };
        let question = input.read(cx).value().trim().to_string();
        if question.is_empty() || self.kb.ask.asking {
            return;
        }
        self.kb.ask.asking = true;
        self.kb.ask.result = None;
        self.kb.ask.raw_open = false;
        cx.notify();
        let prompts = self.data.call(|store| library::prompts(store));
        let answer = cx.background_executor().spawn(async move {
            let prompts = prompts.await.map_err(|e| e.to_string())?;
            ask_call(&question, &prompts)
        });
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                this.kb.ask.asking = false;
                this.kb.ask.result = Some(answer);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn toggle_kb_raw(&mut self, cx: &mut Context<Self>) {
        self.kb.ask.raw_open = !self.kb.ask.raw_open;
        cx.notify();
    }

    /// Picks `topic`, or unpicks it when it is the pick.
    fn kb_topic(&mut self, topic: String, cx: &mut Context<Self>) {
        self.kb.topic = (self.kb.picked() != Some(topic.as_str())).then_some(topic);
        cx.notify();
    }

    fn close_kb_topic(&mut self, cx: &mut Context<Self>) {
        self.kb.topic = None;
        cx.notify();
    }

    fn kb_keep(&mut self, key: String, path: String, cx: &mut Context<Self>) {
        self.kb.keep.insert(key, path);
        cx.notify();
    }

    fn arm_kb_merge(&mut self, key: Option<String>, cx: &mut Context<Self>) {
        self.kb.armed = key;
        self.kb.merge_error = None;
        cx.notify();
    }

    /// Runs `core::kb::merge` (the call `naru kb merge` makes), then reloads.
    fn merge_kb(
        &mut self,
        key: String,
        keep: String,
        drops: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.kb.merging {
            return;
        }
        self.kb.merging = true;
        cx.notify();
        let merged = cx.background_executor().spawn(async move {
            kb::merge(&kb::kb_dir(), &keep, &drops).map_err(|e| e.to_string())
        });
        cx.spawn_in(window, async move |this, cx| {
            let merged = merged.await;
            this.update_in(cx, |this, window, cx| {
                this.kb.merging = false;
                if this.kb.armed.as_deref() == Some(key.as_str()) {
                    this.kb.armed = None;
                }
                match merged {
                    Ok(_) => {
                        this.kb.merge_error = None;
                        this.load_kb(window, cx);
                    }
                    Err(e) => this.kb.merge_error = Some((key, e)),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Opens the note at `path` (a `topics/<t>/<s>.md` path from the list).
    fn open_kb_note(&mut self, path: String, window: &Window, cx: &mut Context<Self>) {
        self.kb.note = Some((path.clone(), None));
        cx.notify();
        let read = path.clone();
        let note = cx
            .background_executor()
            .spawn(async move { kb::show(&kb::kb_dir(), &read).map_err(|e| e.to_string()) });
        cx.spawn_in(window, async move |this, cx| {
            let note = note.await;
            this.update(cx, |this, cx| {
                if let Some((open, slot)) = this.kb.note.as_mut()
                    && *open == path
                {
                    *slot = Some(note);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn close_kb_note(&mut self, cx: &mut Context<Self>) {
        self.kb.note = None;
        cx.notify();
    }

    /// The knowledge base screen's state.
    pub fn kb(&self) -> &Kb {
        &self.kb
    }
}

fn chip(id: String, label: &str, on: bool, cx: &App) -> gpui::Stateful<gpui::Div> {
    theme::button(tagged(id, label.to_string()), on, true, cx).child(label.to_string())
}

/// A `.kb-swatch` / bubble fill and edge for a freshness: green, cyan, amber
/// or muted, as `App.css` gives them (the swatch at .45, the bubble fill at
/// .3 / .25 / .25 / .22).
fn freshness_colours(f: Freshness, p: &theme::Palette) -> (Hsla, Hsla, Hsla) {
    let (edge, fill) = match f {
        Freshness::Week => (p.green, 0.3),
        Freshness::Month => (p.cyan, 0.25),
        Freshness::Quarter => (p.amber, 0.25),
        Freshness::Older => (p.muted, 0.22),
    };
    (edge.opacity(0.45), edge.opacity(fill), edge)
}

fn swatch(f: Freshness, cx: &App) -> gpui::Div {
    div()
        .flex_none()
        .size(px(14.4))
        .rounded_full()
        .bg(freshness_colours(f, theme::palette(cx)).0)
}

/// A `.kb-topic-chip`: the button, as a pill at 1rem with `.3rem .7rem`
/// padding, a freshness swatch then the name and the count muted after it;
/// the picked one carries a 2px `--cyan` ring, drawn as a border (gpui paints
/// a box-shadow under the element, where the translucent fill would show it as
/// a fill).
fn topic_chip(stat: &TopicStat, on: bool, cx: &App) -> gpui::Stateful<gpui::Div> {
    let p = theme::palette(cx);
    let (name, count) = (&stat.topic, stat.count);
    theme::button(
        tagged(format!("kb-topic-{name}"), format!("{name} ({count})")),
        false,
        true,
        cx,
    )
    .gap(px(6.4))
    .px(px(11.2))
    .py(px(4.8))
    .rounded(theme::tokens::RADIUS_PILL)
    .text_size(px(16.))
    .when(on, |d| d.border_2().border_color(p.cyan))
    .child(swatch(stat.freshness, cx))
    .child(name.to_string())
    .child(div().text_color(p.muted).child(count.to_string()))
}

/// A `.cc-panel`: `--surface`, a transparent border, `--r-md`, `1rem 1.1rem
/// 1.1rem` padding; its `h2` in `--text-h`.
fn panel(cx: &App) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap(theme::tokens::SPACE_0_5)
        .pt(theme::tokens::SPACE_1)
        .px(px(17.6))
        .pb(px(17.6))
        .rounded(theme::tokens::RADIUS_MD)
        .border_1()
        .border_color(gpui::transparent_black())
        .bg(theme::palette(cx).surface)
}

fn panel_heading(text: &str, cx: &App) -> gpui::Div {
    theme::h2_scale(div())
        .text_color(theme::palette(cx).text_h)
        .child(text.to_string())
}

/// A `.cc-hint muted` line.
fn hint(text: &str, cx: &App) -> gpui::Div {
    div()
        .text_size(px(12.8))
        .text_color(theme::palette(cx).muted)
        .child(text.to_string())
}

/// A `.tpl-callout`: `--surface`, `--r-md`, an inset 3px left edge in the
/// tone's colour.
fn callout(edge: Hsla, cx: &App) -> gpui::Div {
    div()
        .py(theme::tokens::SPACE_0_5)
        .px(theme::tokens::SPACE_0_75)
        .rounded(theme::tokens::RADIUS_MD)
        .bg(theme::palette(cx).surface)
        .shadow(vec![BoxShadow::new(px(3.), px(0.), edge).inset()])
}

/// A `.kb-stat` card: `--surface`, `--r-md`, the `--ring` edge (as a 1px
/// border, for the reason `topic_chip` gives), a 2rem / 600
/// `--text-h` value over a 1rem muted label.
fn stat(id: &str, value: String, label: &str, cx: &App) -> gpui::Stateful<gpui::Div> {
    let p = theme::palette(cx);
    tagged(id.to_string(), format!("{value} {label}"))
        .role(Role::Label)
        .flex_1()
        .min_w(px(192.))
        .flex()
        .flex_col()
        .gap(px(3.2))
        .py(theme::tokens::SPACE_0_75)
        .px(theme::tokens::SPACE_1)
        .rounded(theme::tokens::RADIUS_MD)
        .bg(p.surface)
        .border_1()
        .border_color(p.ring)
        .child(
            div()
                .text_size(px(32.))
                .font_weight(theme::tokens::WEIGHT_HEADING)
                .text_color(p.text_h)
                .line_height(relative(1.1))
                .child(value),
        )
        .child(
            div()
                .text_size(px(16.))
                .text_color(p.muted)
                .child(label.to_string()),
        )
}

/// The knowledge base screen, or `None` on any other screen.
pub fn render(main: &WeakEntity<Main>, state: &Main, cx: &App) -> Option<AnyElement> {
    if state.screen() != ROUTE {
        return None;
    }
    let kb = &state.kb;
    let body = match &kb.note {
        Some((path, note)) => note_page(main, path, note.as_ref(), kb, cx),
        None => list(main, kb, cx),
    };
    Some(body)
}

/// What stands in for a notes-fed panel's body while the notes load or when
/// they failed to; `None` once they are in.
fn notes_status(kb: &Kb, cx: &App) -> Option<AnyElement> {
    let p = theme::palette(cx);
    match &kb.notes {
        None => Some(
            div()
                .text_color(p.muted)
                .child("Loading…")
                .into_any_element(),
        ),
        Some(Err(e)) => Some(
            callout(p.red, cx)
                .text_color(p.red)
                .child(format!("Could not read the knowledge base: {e}"))
                .into_any_element(),
        ),
        Some(Ok(_)) => None,
    }
}

/// The hit-rate card's value (`NN%`, `—` with no lookups, `…` while loading)
/// and label.
fn hit_card(usage: Option<&Usage>) -> (String, String) {
    match usage {
        None => ("…".to_string(), "lookup hit rate".to_string()),
        Some(u) => {
            let (hits, rate) = hit_rate(u);
            (
                rate.map_or("—".to_string(), |r| format!("{}%", (r * 100.0).round())),
                format!(
                    "lookup hit rate: {hits} of {} lookups found notes, {} used ({} days)",
                    u.lookups, u.useful, u.days
                ),
            )
        }
    }
}

/// The stats row: notes, added or updated this week, the lookup hit rate.
fn stats_row(kb: &Kb, now: i64, cx: &App) -> gpui::Div {
    let notes = kb.notes.as_ref().and_then(|n| n.as_ref().ok());
    let (hit_value, hit_label) = hit_card(kb.usage.as_ref());
    div()
        .flex()
        .flex_wrap()
        .gap(theme::tokens::SPACE_0_75)
        .child(stat(
            "kb-stat-notes",
            notes.map_or("…".to_string(), |n| n.len().to_string()),
            "notes",
            cx,
        ))
        .child(stat(
            "kb-stat-week",
            notes.map_or("…".to_string(), |n| updated_this_week(n, now).to_string()),
            "added or updated this week",
            cx,
        ))
        .child(stat("kb-stat-hit", hit_value, &hit_label, cx))
}

fn list(main: &WeakEntity<Main>, kb: &Kb, cx: &App) -> AnyElement {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    tagged("kb".to_string(), "Knowledge base")
        .role(Role::Group)
        .flex_1()
        .min_h(px(0.))
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap(theme::tokens::SPACE_0_75)
        .child(stats_row(kb, now, cx))
        .child(ask_panel(main, kb, cx))
        .child(topics_panel(main, kb, now, cx))
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap(theme::tokens::SPACE_0_75)
                .child(recent_panel(main, kb, cx))
                .child(dupes_panel(main, kb, cx)),
        )
        .into_any_element()
}

/// The Ask panel: the question box with its button, then the answer, its
/// sources and the raw JSON, or the error.
fn ask_panel(main: &WeakEntity<Main>, kb: &Kb, cx: &App) -> gpui::Div {
    let p = theme::palette(cx);
    let ask = &kb.ask;
    let typed = ask
        .input
        .as_ref()
        .is_some_and(|i| !i.read(cx).value().trim().is_empty());
    let enabled = typed && !ask.asking;
    let label = if ask.asking { "Asking…" } else { "Ask" };
    let mut button = theme::button(tagged("kb-ask".to_string(), label), false, enabled, cx)
        .flex_none()
        .child(label);
    if enabled {
        let main = main.clone();
        button = button
            .bg(p.cyan)
            .text_color(p.on_accent)
            .on_click(move |_, window, cx| {
                main.update(cx, |m, cx| m.ask_kb(window, cx)).ok();
            });
    }
    let field = ask.input.as_ref().map(|input| {
        div()
            .flex_1()
            .min_w(px(0.))
            .debug_selector(|| "kb-ask-input".to_string())
            .child(
                Input::new(input)
                    .accessibility_id("kb-ask-input")
                    .aria_label("Ask the knowledge base")
                    .bg(p.surface_field)
                    .text_size(theme::tokens::TEXT_CONTROL),
            )
    });
    let mut out = panel(cx)
        .child(panel_heading("Ask", cx))
        .child(hint(
            "The same call as naru kb ask: answers come from your notes only.",
            cx,
        ))
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap(theme::tokens::SPACE_0_5)
                .children(field)
                .child(button),
        );
    if ask.asking {
        out = out.child(
            tagged("kb-asking".to_string(), "Asking…")
                .role(Role::Label)
                .text_color(p.muted)
                .child("Asking…"),
        );
    }
    match &ask.result {
        None => out,
        Some(Err(e)) => out.child(
            tagged("kb-ask-error".to_string(), e.clone())
                .role(Role::Label)
                .child(callout(p.red, cx).text_color(p.red).child(e.clone())),
        ),
        Some(Ok(answer)) => out.child(answer_view(main, answer, ask.raw_open, cx)),
    }
}

fn answer_view(main: &WeakEntity<Main>, answer: &Answer, raw_open: bool, cx: &App) -> gpui::Div {
    let p = theme::palette(cx);
    let mut out = div().flex().flex_col().gap(theme::tokens::SPACE_0_5);
    out = out.child(if answer.answer.is_empty() {
        tagged(
            "kb-answer".to_string(),
            "The notes do not answer that.".to_string(),
        )
        .role(Role::Label)
        .child(
            callout(p.muted, cx)
                .text_color(p.muted)
                .child("The notes do not answer that."),
        )
    } else {
        tagged("kb-answer".to_string(), answer.answer.clone())
            .role(Role::Label)
            .child(callout(p.cyan, cx).child(
                TextView::markdown("kb-answer-body", answer.answer.clone()).selectable(true),
            ))
    });
    if !answer.sources.is_empty() {
        let chips = answer.sources.iter().map(|s| {
            let main = main.clone();
            let path = s.path.clone();
            let text = if s.title.is_empty() {
                s.path.clone()
            } else {
                format!("{} · {}", s.title, s.path)
            };
            let cyan = p.cyan;
            theme::mono_meta(tagged(format!("kb-source-{}", s.path), text.clone()), cx)
                .px(px(8.))
                .py(px(2.4))
                .rounded(theme::tokens::RADIUS_SM)
                .bg(cyan.opacity(0.1))
                .text_color(cyan)
                .cursor_pointer()
                .hover(move |s| s.bg(cyan.opacity(0.2)))
                .on_click(move |_, window, cx| {
                    let path = path.clone();
                    main.update(cx, |m, cx| m.open_kb_note(path, window, cx))
                        .ok();
                })
                .child(text)
        });
        out = out
            .child(hint("Sources", cx))
            .child(div().flex().flex_wrap().gap(px(5.6)).children(chips));
    }
    let toggle = main.clone();
    out = out.child(
        tagged("kb-raw".to_string(), "Raw JSON")
            .cursor_pointer()
            .text_size(px(12.8))
            .text_color(p.muted)
            .on_click(move |_, _, cx| {
                toggle.update(cx, |m, cx| m.toggle_kb_raw(cx)).ok();
            })
            .child(format!("{} Raw JSON", if raw_open { "▾" } else { "▸" })),
    );
    if raw_open {
        let json = serde_json::to_string_pretty(&serde_json::json!({
            "answer": answer.answer,
            "sources": answer.sources,
        }))
        .unwrap_or_default();
        out = out.child(
            theme::mono_meta(tagged("kb-raw-json".to_string(), json.clone()), cx)
                .role(Role::Label)
                .flex()
                .flex_col()
                .p(px(10.))
                .rounded(theme::tokens::RADIUS_SM)
                .bg(p.surface_raised)
                .text_color(p.text)
                .children(json.lines().map(|l| div().child(l.to_string()))),
        );
    }
    out
}

/// The map's widest and tallest, in px: the biggest the box fits; the web
/// scales its viewBox to the panel, this draws at the largest scale within
/// these and the panel's width.
const MAP_MAX_W: f64 = 880.0;
const MAP_MAX_H: f64 = 560.0;

/// Sets all four border widths to `w` px (gpui's helpers are whole steps).
fn border_px<E: Styled>(mut el: E, w: f32) -> E {
    let b = &mut el.style().border_widths;
    let w: gpui::AbsoluteLength = px(w).into();
    (b.top, b.right, b.bottom, b.left) = (Some(w), Some(w), Some(w), Some(w));
    el
}

/// One bubble: an absolutely placed circle (fractions of the map box, so it
/// follows the panel's width), `--cyan`-family fill and edge by freshness, the
/// picked one ringed in `--text-h` at 4px; its name and count when they fit.
fn bubble(
    main: &WeakEntity<Main>,
    b: &Bubble,
    bx: &Bounds,
    scale: f64,
    picked: bool,
    cx: &App,
) -> gpui::Stateful<gpui::Div> {
    let p = theme::palette(cx);
    let topic = b.stat.topic.clone();
    let (_, fill, edge) = freshness_colours(b.stat.freshness, p);
    let label = format!(
        "{topic}: {} notes, {}",
        b.stat.count,
        b.stat.freshness.label().to_lowercase()
    );
    let frac = |v: f64, whole: f64| relative((v / whole) as f32);
    let main = main.clone();
    let click = topic.clone();
    let el = tagged(format!("kb-bubble-{topic}"), label)
        .absolute()
        .left(frac(b.x - b.r - bx.x, bx.w))
        .top(frac(b.y - b.r - bx.y, bx.h))
        .w(frac(2.0 * b.r, bx.w))
        .h(frac(2.0 * b.r, bx.h))
        .rounded_full()
        .bg(fill)
        .border_color(if picked { p.text_h } else { edge })
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .overflow_hidden()
        .cursor_pointer()
        .on_click(move |_, _, cx| {
            let topic = click.clone();
            main.update(cx, |m, cx| m.kb_topic(topic, cx)).ok();
        });
    let el = border_px(el, if picked { 4.0 } else { 1.5 });
    match label_size(&topic, b.r) {
        Some(size) => el
            .child(
                div()
                    .whitespace_nowrap()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px((size * scale) as f32))
                    .line_height(relative(1.15))
                    .text_color(p.text_h)
                    .child(topic),
            )
            .child(
                div()
                    .text_size(px((size * 0.8 * scale) as f32))
                    .line_height(relative(1.15))
                    .text_color(p.text_h)
                    .child(b.stat.count.to_string()),
            ),
        None => el,
    }
}

fn topics_panel(main: &WeakEntity<Main>, kb: &Kb, now: i64, cx: &App) -> gpui::Div {
    let p = theme::palette(cx);
    let refresh = main.clone();
    let head = div()
        .flex()
        .items_center()
        .justify_between()
        .child(panel_heading("Topics", cx))
        .child(
            chip("kb-refresh".to_string(), "Refresh", false, cx).on_click(move |_, window, cx| {
                refresh.update(cx, |m, cx| m.load_kb(window, cx)).ok();
            }),
        );
    let out = panel(cx).child(head).child(hint(
        "Bubble size is the number of notes; colour is how recently the topic was updated. \
         Pick one to see its notes.",
        cx,
    ));
    if let Some(status) = notes_status(kb, cx) {
        return out.child(status);
    }
    let Some(Ok(notes)) = &kb.notes else {
        return out;
    };
    if notes.is_empty() {
        return out.child(
            callout(p.muted, cx)
                .text_color(p.muted)
                .child("The knowledge base is empty."),
        );
    }
    let stats = topic_stats(notes, now);
    let bubbles = pack_bubbles(&stats);
    let bx = bubble_bounds(&bubbles, 8.0);
    let picked = kb.picked();
    let map_w = MAP_MAX_W.min(MAP_MAX_H * bx.w / bx.h);
    let scale = map_w / bx.w;
    let legend = div()
        .flex()
        .flex_wrap()
        .gap_x(theme::tokens::SPACE_1)
        .gap_y(px(6.4))
        .text_size(px(16.))
        .children(Freshness::ALL.map(|f| {
            div()
                .flex()
                .items_center()
                .gap(px(6.4))
                .child(swatch(f, cx))
                .child(f.label())
        }));
    let map = tagged("kb-map".to_string(), "Topic bubble map")
        .role(Role::Group)
        .relative()
        .w_full()
        .max_w(px(map_w as f32))
        .aspect_ratio((bx.w / bx.h) as f32)
        .children(bubbles.iter().map(|b| {
            bubble(
                main,
                b,
                &bx,
                scale,
                picked == Some(b.stat.topic.as_str()),
                cx,
            )
        }));
    let chips = div()
        .flex()
        .flex_wrap()
        .gap(px(6.4))
        .mt(theme::tokens::SPACE_0_75)
        .children(stats.iter().map(|s| {
            let (main, topic) = (main.clone(), s.topic.clone());
            topic_chip(s, picked == Some(s.topic.as_str()), cx).on_click(move |_, _, cx| {
                let topic = topic.clone();
                main.update(cx, |m, cx| m.kb_topic(topic, cx)).ok();
            })
        }));
    let out = out.child(legend).child(map).child(chips);
    match picked {
        Some(topic) => {
            let shown = shown(notes, Some(topic));
            let close = main.clone();
            let heading = format!("{topic} · {} notes", shown.len());
            out.child(
                div()
                    .mt(theme::tokens::SPACE_1)
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(theme::tokens::SPACE_0_5)
                            .child(
                                tagged("kb-drill-head".to_string(), heading.clone())
                                    .role(Role::Label)
                                    .text_size(px(19.2))
                                    .font_weight(theme::tokens::WEIGHT_HEADING)
                                    .text_color(p.text_h)
                                    .child(heading),
                            )
                            .child(
                                chip("kb-drill-close".to_string(), "Close", false, cx).on_click(
                                    move |_, _, cx| {
                                        close.update(cx, |m, cx| m.close_kb_topic(cx)).ok();
                                    },
                                ),
                            ),
                    )
                    .child(note_rows(main, shown, "kb-drill-note-", false, cx)),
            )
        }
        None => out,
    }
}

/// A `.kb-note-list`: each note as a row, title over meta, a `--hairline`
/// rule between rows, its id `prefix` + the path; the topic shown on a
/// `show_topic` list.
fn note_rows(
    main: &WeakEntity<Main>,
    notes: Vec<&ListedNote>,
    prefix: &str,
    show_topic: bool,
    cx: &App,
) -> AnyElement {
    let p = theme::palette(cx);
    let last = notes.len().saturating_sub(1);
    let rows = notes.into_iter().enumerate().map(|(at, n)| {
        let (main, path) = (main.clone(), n.info.path.clone());
        let cyan = p.cyan;
        let meta = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(theme::tokens::SPACE_0_35)
            .text_size(px(14.4))
            .when(show_topic, |d| {
                d.child(div().text_color(p.cyan).child(n.info.topic.clone()))
            })
            .children(n.info.tags.iter().map(|t| {
                div()
                    .px(px(7.2))
                    .py(px(0.8))
                    .rounded(theme::tokens::RADIUS_SM)
                    .bg(p.surface_raised)
                    .text_color(p.text)
                    .child(t.clone())
            }))
            .child(
                div()
                    .text_color(p.muted)
                    .child(n.info.updated.chars().take(10).collect::<String>()),
            );
        tagged(format!("{prefix}{}", n.info.path), n.info.title.clone())
            .flex()
            .flex_col()
            .gap(px(3.2))
            .py(px(8.8))
            .when(at != last, |d| d.border_b_1().border_color(p.hairline))
            .cursor_pointer()
            .on_click(move |_, window, cx| {
                let path = path.clone();
                main.update(cx, |m, cx| m.open_kb_note(path, window, cx))
                    .ok();
            })
            .child(
                div()
                    .id(SharedString::from(format!("{prefix}title-{at}")))
                    .text_size(px(16.8))
                    .text_color(p.text_h)
                    .hover(move |s| s.text_color(cyan).underline())
                    .child(n.info.title.clone()),
            )
            .child(meta)
    });
    div().flex().flex_col().children(rows).into_any_element()
}

/// A column of the two-up row (`.kb-columns`): grows, wraps under 384px.
fn column(cx: &App) -> gpui::Div {
    panel(cx).flex_1().min_w(px(384.))
}

fn recent_panel(main: &WeakEntity<Main>, kb: &Kb, cx: &App) -> gpui::Div {
    let p = theme::palette(cx);
    let out = column(cx).child(panel_heading("Recent notes", cx));
    if let Some(status) = notes_status(kb, cx) {
        return out.child(status);
    }
    match &kb.notes {
        Some(Ok(notes)) if notes.is_empty() => {
            out.child(div().text_color(p.muted).child("No notes yet."))
        }
        Some(Ok(notes)) => out.child(note_rows(
            main,
            recent_notes(notes, RECENT_LIMIT),
            "kb-note-",
            true,
            cx,
        )),
        _ => out,
    }
}

fn dupes_panel(main: &WeakEntity<Main>, kb: &Kb, cx: &App) -> gpui::Div {
    let p = theme::palette(cx);
    let out = column(cx)
        .child(panel_heading("Duplicates to merge", cx))
        .child(hint(
            "Near-duplicate notes, as naru kb dupes finds them. Merging keeps the chosen note, \
         folds in the lines it lacks and deletes the others.",
            cx,
        ));
    match &kb.dupes {
        None => out.child(div().text_color(p.muted).child("Loading…")),
        Some(Err(e)) => out.child(
            callout(p.red, cx)
                .text_color(p.red)
                .child(format!("Could not look for duplicates: {e}")),
        ),
        Some(Ok(clusters)) if clusters.is_empty() => {
            out.child(div().text_color(p.muted).child("No near-duplicates."))
        }
        Some(Ok(clusters)) => out.child(
            div()
                .flex()
                .flex_col()
                .gap(theme::tokens::SPACE_0_75)
                .children(clusters.iter().map(|c| dupe_cluster(main, kb, c, cx))),
        ),
    }
}

/// A radio (`input[type=radio]`): a ring, with a dot when on.
fn radio(on: bool, cx: &App) -> gpui::Div {
    let p = theme::palette(cx);
    let ring = div()
        .flex_none()
        .size(px(16.))
        .rounded_full()
        .border_1()
        .border_color(if on { p.cyan } else { p.muted })
        .flex()
        .items_center()
        .justify_center();
    ring.when(on, |d| {
        d.child(div().size(px(8.)).rounded_full().bg(p.cyan))
    })
}

/// One cluster: its notes, a choice of which to keep, and a Merge armed in
/// place (the web's `ConfirmDelete`) before it runs.
fn dupe_cluster(
    main: &WeakEntity<Main>,
    kb: &Kb,
    c: &Cluster,
    cx: &App,
) -> gpui::Stateful<gpui::Div> {
    let p = theme::palette(cx);
    let key = cluster_key(c);
    let first = c.notes[0].path.clone();
    let keep = kb
        .keep
        .get(&key)
        .filter(|k| c.notes.iter().any(|n| &n.path == *k))
        .unwrap_or(&first)
        .clone();
    let name_of = |n: &naru::core::kb::ClusterNote| {
        if n.title.is_empty() {
            n.path.clone()
        } else {
            n.title.clone()
        }
    };
    let drops: Vec<String> = c
        .notes
        .iter()
        .filter(|n| n.path != keep)
        .map(|n| n.path.clone())
        .collect();
    let keep_title = c
        .notes
        .iter()
        .find(|n| n.path == keep)
        .map_or_else(|| keep.clone(), name_of);
    let rows = c
        .notes
        .iter()
        .map(|n| {
            let on = n.path == keep;
            let (pick, open) = (main.clone(), main.clone());
            let (key, path, open_path) = (key.clone(), n.path.clone(), n.path.clone());
            let title = name_of(n);
            let cyan = p.cyan;
            div()
                .flex()
                .items_center()
                .gap(theme::tokens::SPACE_0_5)
                .child(
                    tagged(format!("kb-keep-{}", n.path), format!("Keep {title}"))
                        .role(Role::RadioButton)
                        .flex()
                        .items_center()
                        .gap(px(4.8))
                        .cursor_pointer()
                        .on_click(move |_, _, cx| {
                            let (key, path) = (key.clone(), path.clone());
                            pick.update(cx, |m, cx| m.kb_keep(key, path, cx)).ok();
                        })
                        .child(radio(on, cx))
                        .child(
                            div()
                                .w(px(40.))
                                .text_size(px(13.6))
                                .text_color(p.green)
                                .child(if on { "keep" } else { "" }),
                        ),
                )
                .child(
                    tagged(format!("kb-dupe-note-{}", n.path), title.clone())
                        .flex_1()
                        .min_w(px(0.))
                        .text_size(px(16.8))
                        .text_color(p.text_h)
                        .cursor_pointer()
                        .hover(move |s| s.text_color(cyan).underline())
                        .on_click(move |_, window, cx| {
                            let path = open_path.clone();
                            open.update(cx, |m, cx| m.open_kb_note(path, window, cx))
                                .ok();
                        })
                        .child(title),
                )
        })
        .collect::<Vec<_>>();
    let merge = if kb.armed.as_deref() == Some(key.as_str()) {
        let message = format!(
            "Keep “{keep_title}” and delete {} note{}?",
            drops.len(),
            if drops.len() == 1 { "" } else { "s" }
        );
        let (confirm, cancel) = (main.clone(), main.clone());
        let confirm_key = key.clone();
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(theme::tokens::SPACE_0_5)
            .child(
                tagged(format!("kb-merge-message-{first}"), message.clone())
                    .role(Role::Label)
                    .child(message),
            )
            .child(
                crate::workflows::danger(format!("kb-merge-confirm-{first}"), "confirm", cx)
                    .on_click(move |_, window, cx| {
                        let (key, keep, drops) = (confirm_key.clone(), keep.clone(), drops.clone());
                        confirm
                            .update(cx, |m, cx| m.merge_kb(key, keep, drops, window, cx))
                            .ok();
                    }),
            )
            .child(
                theme::button(
                    tagged(format!("kb-merge-cancel-{first}"), "cancel"),
                    false,
                    true,
                    cx,
                )
                .child("cancel")
                .on_click(move |_, _, cx| {
                    cancel.update(cx, |m, cx| m.arm_kb_merge(None, cx)).ok();
                }),
            )
    } else {
        let arm = main.clone();
        let arm_key = key.clone();
        div().flex().child(
            crate::workflows::danger(format!("kb-merge-{first}"), "Merge", cx).on_click(
                move |_, _, cx| {
                    let key = arm_key.clone();
                    arm.update(cx, |m, cx| m.arm_kb_merge(Some(key), cx)).ok();
                },
            ),
        )
    };
    let error = kb
        .merge_error
        .as_ref()
        .filter(|(k, _)| *k == key)
        .map(|(_, e)| {
            tagged(format!("kb-merge-error-{first}"), e.clone())
                .role(Role::Label)
                .text_color(p.red)
                .child(e.clone())
        });
    tagged(format!("kb-dupe-{first}"), "Near-duplicate notes")
        .role(Role::Group)
        .flex()
        .flex_col()
        .gap(theme::tokens::SPACE_0_5)
        .p(theme::tokens::SPACE_0_75)
        .rounded(theme::tokens::RADIUS_MD)
        .bg(p.surface_raised)
        .child(hint(
            &format!("{} notes, similarity {:.2}", c.notes.len(), c.score),
            cx,
        ))
        .children(rows)
        .child(merge)
        .children(error)
}

fn note_page(
    main: &WeakEntity<Main>,
    path: &str,
    note: Option<&Result<Note, String>>,
    kb: &Kb,
    cx: &App,
) -> AnyElement {
    let p = theme::palette(cx);
    let muted = p.muted;
    let back = main.clone();
    let info = kb
        .notes
        .as_ref()
        .and_then(|n| n.as_ref().ok())
        .and_then(|notes| notes.iter().find(|n| n.info.path == path));
    let title = info.map_or_else(|| path.to_string(), |n| n.info.title.clone());
    let content = match note {
        None => div().text_color(muted).child("Loading…").into_any_element(),
        Some(Err(e)) => div()
            .text_color(p.red)
            .child(format!("Could not read the note: {e}"))
            .into_any_element(),
        Some(Ok(note)) => {
            let mut heading_at = 0;
            let parts = blocks(&note.body)
                .into_iter()
                .enumerate()
                .map(|(at, block)| match block {
                    Block::Heading { level, text } => {
                        heading_at += 1;
                        let el = tagged(format!("kb-heading-{heading_at}"), text.clone())
                            .role(Role::Heading)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text_h)
                            .mt_2();
                        match level {
                            1 => el.text_2xl(),
                            2 => el.text_xl(),
                            3 => el.text_lg(),
                            _ => el,
                        }
                        .child(text)
                        .into_any_element()
                    }
                    Block::Markdown(text) => TextView::markdown(("kb-note-body", at as u64), text)
                        .selectable(true)
                        .into_any_element(),
                });
            let sessions = (!note.sessions.is_empty())
                .then(|| format!("sessions: {}", note.sessions.join(", ")));
            div()
                .flex()
                .flex_col()
                .gap_2()
                .when_some(sessions, |d, s| d.child(div().text_color(muted).child(s)))
                .children(parts)
                .into_any_element()
        }
    };
    let meta = info.map(|n| {
        let mut meta = vec![n.info.topic.clone(), n.info.updated.clone()];
        if !n.info.tags.is_empty() {
            meta.push(n.info.tags.join(", "));
        }
        meta.join(" · ")
    });
    tagged("kb-note".to_string(), title.clone())
        .role(Role::Group)
        .flex_1()
        .min_h(px(0.))
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .child(
            panel(cx)
                .child(
                    div()
                        .flex()
                        .child(chip("kb-back".to_string(), "Back", false, cx).on_click(
                            move |_, _, cx| {
                                back.update(cx, |m, cx| m.close_kb_note(cx)).ok();
                            },
                        )),
                )
                .child(
                    theme::h2_scale(tagged("kb-note-title".to_string(), title.clone()))
                        .role(Role::Label)
                        .text_color(p.text_h)
                        .child(title),
                )
                .when_some(meta, |d, meta| d.child(div().text_color(muted).child(meta)))
                .child(theme::mono_meta(div(), cx).child(path.to_string()))
                .child(content),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use naru::core::kb::NoteInfo;

    fn h(level: u8, text: &str) -> Block {
        Block::Heading {
            level,
            text: text.into(),
        }
    }

    fn md(text: &str) -> Block {
        Block::Markdown(text.into())
    }

    #[test]
    fn a_body_splits_at_its_atx_headings() {
        let body = "intro line\n\n# Title\npara one\n\n## Sub ##\n- a\n- b\n   ### Deep\n";
        assert_eq!(
            blocks(body),
            [
                md("intro line"),
                h(1, "Title"),
                md("para one"),
                h(2, "Sub"),
                md("- a\n- b"),
                h(3, "Deep"),
            ]
        );
    }

    #[test]
    fn hashes_that_are_not_headings_stay_text() {
        let body = "#tag not a heading\n    # indented code\n####### seven\n```\n# in a fence\n```\nC# rocks";
        assert_eq!(blocks(body), [md(body)]);
    }

    #[test]
    fn a_closing_run_needs_a_space_and_an_empty_heading_is_kept() {
        assert_eq!(heading("# C#"), Some((1, "C#".into())));
        assert_eq!(heading("## a ##"), Some((2, "a".into())));
        assert_eq!(heading("#"), Some((1, String::new())));
        assert_eq!(heading("# #"), Some((1, String::new())));
        assert_eq!(heading("~~~ # x"), None);
        assert_eq!(
            heading("## Using `foo` and **bar**"),
            Some((2, "Using foo and bar".into()))
        );
    }

    #[test]
    fn a_fence_closes_only_on_a_matching_bare_run_at_least_as_long() {
        // A shorter run, or one with an info string, does not close it.
        let body = "````\n```\n# code\n```rust\n# code\n````\n# Real";
        assert_eq!(
            blocks(body),
            [md("````\n```\n# code\n```rust\n# code\n````"), h(1, "Real")]
        );
        // Inline code with backticks is not a fence.
        let body = "```inline``` text\n# Real";
        assert_eq!(blocks(body), [md("```inline``` text"), h(1, "Real")]);
        // Four spaces is code, not a fence.
        assert_eq!(fence("    ```"), None);
    }

    #[test]
    fn a_tilde_fence_is_closed_only_by_tildes() {
        let body = "~~~\n```\n# still code\n~~~\n# Real";
        assert_eq!(
            blocks(body),
            [md("~~~\n```\n# still code\n~~~"), h(1, "Real")]
        );
    }

    fn note(path: &str, topic: &str, updated: &str) -> ListedNote {
        ListedNote {
            info: NoteInfo {
                path: path.into(),
                id: None,
                topic: topic.into(),
                title: path.into(),
                tags: Vec::new(),
                updated: updated.into(),
                sessions: Vec::new(),
            },
            first_seen: None,
            last_seen: None,
            seen: 0,
        }
    }

    #[test]
    fn this_week_counts_notes_updated_in_the_last_seven_days() {
        // 2026-01-10T00:00:00Z.
        let now = crate::cc::parse_iso_unix("2026-01-10T00:00:00Z").unwrap();
        let notes = vec![
            note("a", "t", "2026-01-09T12:00:00Z"),
            note("b", "t", "2026-01-03"),
            note("c", "t", "2026-01-02T23:59:59Z"),
            note("d", "t", "not a date"),
        ];
        assert_eq!(updated_this_week(&notes, now), 2);
    }

    #[test]
    fn the_topic_list_is_newest_first() {
        let notes = vec![
            note("topics/b/x.md", "b", "2026-01-02"),
            note("topics/a/y.md", "a", "2026-01-01"),
            note("topics/b/z.md", "b", "2026-01-03"),
            note("topics/b/w.md", "b", "2026-01-03"),
        ];
        let paths = |v: Vec<&ListedNote>| v.iter().map(|n| n.info.path.clone()).collect::<Vec<_>>();
        assert_eq!(
            paths(shown(&notes, None)),
            [
                "topics/b/w.md",
                "topics/b/z.md",
                "topics/b/x.md",
                "topics/a/y.md"
            ]
        );
        assert_eq!(paths(shown(&notes, Some("a"))), ["topics/a/y.md"]);
    }
}
