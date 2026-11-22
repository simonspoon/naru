//! The builder's node canvas (task 2912, stage 2): the port of
//! `frontend/src/WorkflowCanvas.tsx` that fills [`crate::workflows::canvas_slot`].
//!
//! The rules (what a card shows, where each handle sits, whether a wire may
//! exist and as which edge, the inspector's typed fields, the auto layout)
//! are `wf_model`'s; this file draws them and turns mouse input into `Store`
//! calls, each on the data thread, the call the API handler makes:
//! `create_workflow_node` (a palette click), `update_workflow_node` (a card
//! drag's x/y, the inspector's Save, a parallel / join label edit, auto
//! layout), `create_workflow_edge_kind` (a wire), `delete_workflow_node` and
//! `delete_workflow_edge`. A refusal, the model's or the store's, shows in
//! `wf-canvas-error` (or the inspector's own `wf-inspector-error` for Save).
//!
//! Everything is drawn in the stage's own pixel space: a card sits at
//! `pan + node.x * zoom`, edges are painted with `canvas()` and `PathBuilder`
//! under the cards, and the handles, the edge label pills and the cards are
//! plain elements so the accessibility tree and the headless tests can find
//! them. The state lives in the [`Builder`](crate::workflows::Builder), so it
//! survives a switch to the run tabs and a reload.
//!
//! Mouse model (all with no modifier): a press on a card starts a drag that is
//! a click until the pointer has moved [`SLOP`] px; a press on a source handle
//! starts a wire; a press on the background pans; the wheel zooms about the
//! pointer. The move and the release are taken on the stage, so a drag
//! survives leaving the element it started on.

use crate::library::{act, group};
use crate::panels::tagged;
use crate::prefs::{TEXT_HINT, button, error_label, label, line_input, muted, switch, textarea};
use crate::wf_model::{self as m, Control, Source};
use crate::{Main, layout::Layout};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Bounds, Context, Entity, Hsla, InteractiveElement,
    IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement,
    PathBuilder, Pixels, ScrollEvent, ScrollHandle, StatefulInteractiveElement, Styled,
    Subscription, WeakEntity, Window, canvas, div, point, px,
};
use gpui_component::ActiveTheme;
use gpui_component::input::{InputEvent, InputState, Textarea, TextareaState};
use naru::core::{
    WorkflowEdge, WorkflowEdgeKind, WorkflowNode, WorkflowNodeKind, WorkflowNodeNew,
    WorkflowNodePatch, WorkflowStepStatus, WorkflowView,
};
use serde_json::{Value, json};
use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

pub const MIN_ZOOM: f32 = 0.3;
pub const MAX_ZOOM: f32 = 2.0;
const ZOOM_STEP: f32 = 1.2;
/// A press that moves less than this many px is a click, not a drag.
pub const SLOP: f32 = 3.0;
/// A handle's radius in canvas px (its hit box is the whole circle).
const HANDLE_R: f32 = 7.0;
/// A wire dropped within this many screen px of a target handle lands on it.
const DROP_RADIUS: f32 = 16.0;
/// How long the wheel must be still before the zoom is written to the layout.
const WHEEL_SETTLE: std::time::Duration = std::time::Duration::from_millis(400);
const STAGE_H: f32 = 480.0;
const PALETTE_W: f32 = 150.0;
const INSPECTOR_W: f32 = 320.0;
/// The most inputs a join offers.
const MAX_INPUTS: usize = 32;
/// Where the per-workflow pan and zoom live in `Layout::panels`.
const VIEW_KEY: &str = "wf-view";

type Pt = (f32, f32);

// --- pure ----------------------------------------------------------------------

/// The pan and zoom after zooming by `factor` about `cursor` (stage px): the
/// canvas point under the cursor stays under it. Zoom is clamped.
pub fn zoom_about(pan: Pt, zoom: f32, factor: f32, cursor: Pt) -> (Pt, f32) {
    let next = (zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
    let k = next / zoom;
    (
        (
            cursor.0 - (cursor.0 - pan.0) * k,
            cursor.1 - (cursor.1 - pan.1) * k,
        ),
        next,
    )
}

/// A view that shows `bbox` (min x, min y, width, height in canvas px) whole in
/// a stage of `stage` px, centred, never zoomed in past 1.
pub fn fit_view(bbox: (f32, f32, f32, f32), stage: Pt) -> (Pt, f32) {
    let (x, y, w, h) = bbox;
    let zoom = ((stage.0 - 60.) / w.max(1.))
        .min((stage.1 - 60.) / h.max(1.))
        .clamp(MIN_ZOOM, 1.0);
    (
        (
            (stage.0 - w * zoom) / 2. - x * zoom,
            (stage.1 - h * zoom) / 2. - y * zoom,
        ),
        zoom,
    )
}

/// Where a palette click puts a node (`addNode`): a little in from the top-left
/// of what is on screen, staggered by how many nodes there are so a run of
/// clicks does not stack.
pub fn free_spot(count: usize, pan: Pt, zoom: f32) -> (f64, f64) {
    let stagger = (count % 5) as f32 * 40.;
    (
        (((80. - pan.0) / zoom) + stagger).round() as f64,
        (((80. - pan.1) / zoom) + stagger).round() as f64,
    )
}

/// An edge's curve in stage px: a cubic with horizontal tangents, flattened.
pub fn bezier(a: Pt, b: Pt, zoom: f32) -> Vec<Pt> {
    let dx = ((b.0 - a.0).abs() / 2.).max(40. * zoom);
    let (c1, c2) = ((a.0 + dx, a.1), (b.0 - dx, b.1));
    (0..=24)
        .map(|i| {
            let t = i as f32 / 24.;
            let u = 1. - t;
            let f = |p0: f32, p1: f32, p2: f32, p3: f32| {
                u * u * u * p0 + 3. * u * u * t * p1 + 3. * u * t * t * p2 + t * t * t * p3
            };
            (f(a.0, c1.0, c2.0, b.0), f(a.1, c1.1, c2.1, b.1))
        })
        .collect()
}

/// The status word a card wears for its step in the shown run.
pub fn status_word(status: Option<WorkflowStepStatus>, handled: bool) -> Option<String> {
    let s = status?;
    Some(if s == WorkflowStepStatus::Failed && handled {
        "failed · handled".to_string()
    } else {
        s.as_str().to_string()
    })
}

// --- state ---------------------------------------------------------------------

/// What is selected on the canvas.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Selection {
    Node(i64),
    Edge(i64),
}

enum Drag {
    Pan {
        from: Pt,
        pan: Pt,
        moved: bool,
    },
    Card {
        id: i64,
        from: Pt,
        delta: Pt,
        moved: bool,
    },
    Wire {
        node: i64,
        handle: String,
        /// The pointer, in stage px.
        cursor: Pt,
    },
}

/// The entry box of a text field. The other controls (choices, switches,
/// pickers, check boxes) have no state of their own: they live in the
/// inspector's working config.
#[derive(Clone)]
enum Ctl {
    Line(Entity<InputState>),
    Area(Entity<TextareaState>),
}

/// One text field: a spec's (`generic` is `None`; `id` is the spec's) or a
/// generic row's for a key no spec names (`id` is the key).
struct FieldRow {
    id: String,
    generic: Option<(String, m::FieldKind)>,
    ctl: Ctl,
}

/// One row editor (script values, decide options, switch cases): its rows of
/// entry boxes, in the order shown. The draft reads them back as text.
struct RowEdit {
    /// The field spec's id.
    id: String,
    kind: m::RowKind,
    rows: Vec<Vec<Entity<InputState>>>,
}

/// The inspector's draft of the selected node.
struct Inspector {
    node: i64,
    kind: WorkflowNodeKind,
    title: Entity<InputState>,
    /// The config the non-text controls edit.
    cfg: Value,
    /// The generic rows (keys no spec of the kind names), in key order.
    generic: Vec<m::Field>,
    rows: Vec<FieldRow>,
    /// The row editors of the fields edited as rows.
    edits: Vec<RowEdit>,
    /// What the node held when the draft was built or last saved.
    base: (String, Value),
    /// The config the untouched draft builds to (what a save of no edits
    /// would send); an edit is a draft that differs from it.
    clean: Value,
    /// A refused Save.
    error: Option<String>,
    saving: bool,
    _subs: Vec<Subscription>,
}

/// The canvas's state, held by the builder.
pub struct Canvas {
    pan: Pt,
    zoom: f32,
    selection: Option<Selection>,
    inspector: Option<Inspector>,
    /// The node editor shown as a dialog (the draft is the same).
    expanded: bool,
    /// The node whose output panel is open (one at a time).
    output: Option<i64>,
    /// Whether the output log follows its tail (the person has not scrolled up).
    output_follow: Rc<Cell<bool>>,
    output_scroll: ScrollHandle,
    /// What the pickers offer, read when an inspector is built.
    refs: m::Refs,
    /// A failed read of the pickers' lists.
    refs_error: Option<String>,
    error: Option<String>,
    drag: Option<Drag>,
    /// A dropped card's position until the reload that confirms it.
    moved: HashMap<i64, (f64, f64)>,
    /// Counts wheel events, so only the last one's timer saves the view.
    wheel: u64,
    /// The stage's bounds, as last painted.
    bounds: Rc<Cell<Bounds<Pixels>>>,
}

impl Default for Canvas {
    fn default() -> Self {
        Canvas {
            pan: (0., 0.),
            zoom: 1.,
            selection: None,
            inspector: None,
            expanded: false,
            output: None,
            output_follow: Rc::new(Cell::new(true)),
            output_scroll: ScrollHandle::new(),
            refs: m::Refs::default(),
            refs_error: None,
            error: None,
            drag: None,
            moved: HashMap::new(),
            wheel: 0,
            bounds: Rc::new(Cell::new(Bounds::default())),
        }
    }
}

impl Canvas {
    /// The canvas of workflow `id` with the view the layout remembers for it.
    pub fn restored(layout: &Layout, id: i64) -> Canvas {
        let mut c = Canvas::default();
        let saved = layout
            .panels
            .get(VIEW_KEY)
            .and_then(|v| v.get(id.to_string()));
        if let Some(v) = saved {
            let n = |k: &str| v.get(k).and_then(Value::as_f64).map(|f| f as f32);
            if let (Some(tx), Some(ty), Some(scale)) = (n("tx"), n("ty"), n("scale")) {
                c.pan = (tx, ty);
                c.zoom = scale.clamp(MIN_ZOOM, MAX_ZOOM);
            }
        }
        c
    }

    pub fn pan(&self) -> (f32, f32) {
        self.pan
    }

    pub fn zoom(&self) -> f32 {
        self.zoom
    }

    pub fn selection(&self) -> Option<Selection> {
        self.selection
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Whether the inspector holds a draft of node `id`.
    pub fn inspecting(&self, id: i64) -> bool {
        self.inspector.as_ref().is_some_and(|i| i.node == id)
    }

    fn stage(&self) -> (Pt, Pt) {
        let b = self.bounds.get();
        (
            (f32::from(b.origin.x), f32::from(b.origin.y)),
            (f32::from(b.size.width), f32::from(b.size.height)),
        )
    }

    /// A window point in stage px.
    fn rel(&self, p: Pt) -> Pt {
        let (o, _) = self.stage();
        (p.0 - o.0, p.1 - o.1)
    }

    fn to_canvas(&self, stage: Pt) -> Pt {
        (
            (stage.0 - self.pan.0) / self.zoom,
            (stage.1 - self.pan.1) / self.zoom,
        )
    }
}

fn pt_of(p: gpui::Point<Pixels>) -> Pt {
    (f32::from(p.x), f32::from(p.y))
}

impl Main {
    fn canvas_mut(&mut self) -> Option<&mut Canvas> {
        self.workflows.builder.as_mut().map(|b| &mut b.canvas)
    }

    fn builder_view(&self) -> Option<&WorkflowView> {
        self.workflows.builder.as_ref()?.view()
    }

    fn canvas_read_only(&self) -> bool {
        self.workflows
            .builder
            .as_ref()
            .is_none_or(|b| b.read_only())
    }

    /// The nodes as drawn: a dropped card and one being dragged at their new
    /// positions.
    fn canvas_nodes(&self) -> Vec<WorkflowNode> {
        let Some(b) = self.workflows.builder.as_ref() else {
            return Vec::new();
        };
        let (Some(view), c) = (b.view(), &b.canvas) else {
            return Vec::new();
        };
        view.nodes
            .iter()
            .cloned()
            .map(|mut n| {
                if let Some(&(x, y)) = c.moved.get(&n.id) {
                    (n.x, n.y) = (x, y);
                }
                if let Some(Drag::Card {
                    id,
                    delta,
                    moved: true,
                    ..
                }) = &c.drag
                    && *id == n.id
                {
                    n.x += (delta.0 / c.zoom) as f64;
                    n.y += (delta.1 / c.zoom) as f64;
                }
                n
            })
            .collect()
    }

    // --- sync ---

    /// Called after every read of the builder: forgets what is no longer
    /// there (a deleted node closes its inspector) and builds the inspector of
    /// the selected node. A draft with unsaved edits is kept when the node
    /// changed elsewhere; a clean one follows it.
    pub(crate) fn sync_canvas(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(view) = self.builder_view().cloned() else {
            return;
        };
        let dirty = self.inspector_dirty(cx);
        let Some(c) = self.canvas_mut() else {
            return;
        };
        // A dropped card keeps its place until a read shows it there.
        c.moved.retain(|id, &mut (x, y)| {
            view.nodes
                .iter()
                .any(|n| n.id == *id && (n.x, n.y) != (x, y))
        });
        match c.selection {
            Some(Selection::Node(id)) => match view.nodes.iter().find(|n| n.id == id) {
                None => {
                    c.selection = None;
                    c.inspector = None;
                    c.expanded = false;
                }
                Some(node) => {
                    let stored = (node.title.clone(), node.config.clone());
                    let stale = c.inspector.as_ref().is_none_or(|i| i.node != id)
                        || c.inspector
                            .as_ref()
                            .is_some_and(|i| i.base != stored && !dirty);
                    if stale {
                        let ins = Self::build_inspector(node, window, cx);
                        if let Some(c) = self.canvas_mut() {
                            c.inspector = Some(ins);
                        }
                        self.load_refs(window, cx);
                    }
                }
            },
            Some(Selection::Edge(id)) => {
                c.inspector = None;
                c.expanded = false;
                if !view.edges.iter().any(|e| e.id == id) {
                    c.selection = None;
                }
            }
            None => {
                c.inspector = None;
                c.expanded = false;
            }
        }
        cx.notify();
    }

    fn build_inspector(
        node: &WorkflowNode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Inspector {
        let title = cx.new(|cx| InputState::new(window, cx).default_value(node.title.clone()));
        let mut subs = vec![cx.subscribe(&title, |_, _, _: &InputEvent, cx| cx.notify())];
        let mut rows: Vec<FieldRow> = Vec::new();
        let mut entry = |text: String, area: bool, window: &mut Window, cx: &mut Context<Self>| {
            if area {
                let a = cx.new(|cx| {
                    TextareaState::new(window, cx)
                        .auto_grow(2, 8)
                        .default_value(text)
                });
                subs.push(cx.subscribe(&a, |_, _, _: &InputEvent, cx| cx.notify()));
                Ctl::Area(a)
            } else {
                let i = cx.new(|cx| InputState::new(window, cx).default_value(text));
                subs.push(cx.subscribe(&i, |_, _, _: &InputEvent, cx| cx.notify()));
                Ctl::Line(i)
            }
        };
        // One entry box per text field id (a field may be declared twice with
        // another hint for another condition).
        let mut edits: Vec<RowEdit> = Vec::new();
        for spec in m::inspector_fields(node.kind) {
            if let Some(kind) = m::row_kind(spec.control) {
                if !edits.iter().any(|e| e.id == spec.id) {
                    let rows = m::initial_rows(kind, spec.key, &node.config)
                        .iter()
                        .map(|r| {
                            r.iter()
                                .filter_map(|t| match entry(t.clone(), false, window, cx) {
                                    Ctl::Line(i) => Some(i),
                                    Ctl::Area(_) => None,
                                })
                                .collect()
                        })
                        .collect();
                    edits.push(RowEdit {
                        id: spec.id.to_string(),
                        kind,
                        rows,
                    });
                }
            } else if m::is_text(spec.control) && !rows.iter().any(|r| r.id == spec.id) {
                let ctl = entry(
                    m::spec_text(spec, &node.config),
                    m::is_area(spec.control),
                    window,
                    cx,
                );
                rows.push(FieldRow {
                    id: spec.id.to_string(),
                    generic: None,
                    ctl,
                });
            }
        }
        let generic = m::generic_fields(node.kind, &node.config);
        for f in &generic {
            let wants_entry = match f.kind {
                m::FieldKind::Bool => false,
                m::FieldKind::Text => m::choices(node.kind, &f.key).is_none(),
                _ => true,
            };
            if wants_entry {
                let area = f.kind == m::FieldKind::Json
                    || f.text.contains('\n')
                    || f.text.chars().count() > 60;
                let ctl = entry(f.text.clone(), area, window, cx);
                rows.push(FieldRow {
                    id: f.key.clone(),
                    generic: Some((f.key.clone(), f.kind)),
                    ctl,
                });
            }
        }
        let mut texts = m::initial_texts(node.kind, &node.config);
        for spec in m::inspector_fields(node.kind) {
            if let Some(kind) = m::row_kind(spec.control) {
                let rows = m::initial_rows(kind, spec.key, &node.config);
                texts.insert(spec.id.to_string(), m::rows_text(kind, &rows));
            }
        }
        let typed: Vec<(String, m::FieldKind, String)> = generic
            .iter()
            .filter(|f| rows.iter().any(|r| r.generic.is_some() && r.id == f.key))
            .map(|f| (f.key.clone(), f.kind, f.text.clone()))
            .collect();
        let clean = m::build_config(node.kind, &node.config, &texts, &typed)
            .unwrap_or_else(|_| node.config.clone());
        Inspector {
            node: node.id,
            kind: node.kind,
            title,
            cfg: node.config.clone(),
            generic,
            rows,
            edits,
            base: (node.title.clone(), node.config.clone()),
            clean,
            error: None,
            saving: false,
            _subs: subs,
        }
    }

    /// The inspector's draft as a title and a whole config, or the first
    /// error (a field that does not fit, a required one left blank, an empty
    /// title).
    fn inspector_draft(&self, cx: &App) -> Option<Result<(i64, String, Value), String>> {
        let b = self.workflows.builder.as_ref()?;
        let ins = b.canvas.inspector.as_ref()?;
        b.view()?.nodes.iter().find(|n| n.id == ins.node)?;
        let title = ins.title.read(cx).value().to_string();
        let text_of = |ctl: &Ctl| match ctl {
            Ctl::Line(i) => i.read(cx).value().to_string(),
            Ctl::Area(a) => a.read(cx).value().to_string(),
        };
        let mut texts = HashMap::new();
        let mut generic = Vec::new();
        for edit in &ins.edits {
            texts.insert(
                edit.id.clone(),
                m::rows_text(edit.kind, &edit_texts(edit, cx)),
            );
        }
        for row in &ins.rows {
            match &row.generic {
                None => {
                    texts.insert(row.id.clone(), text_of(&row.ctl));
                }
                Some((key, kind)) => generic.push((key.clone(), *kind, text_of(&row.ctl))),
            }
        }
        let config = match m::build_config(ins.kind, &ins.cfg, &texts, &generic) {
            Ok(c) => c,
            Err(e) => return Some(Err(e)),
        };
        if title.trim().is_empty() {
            return Some(Err("a node needs a title".to_string()));
        }
        Some(Ok((ins.node, title.trim().to_string(), config)))
    }

    /// The title the inspector's draft holds (for a check that an unsaved
    /// edit survived).
    pub fn inspector_draft_title(&self, cx: &App) -> Option<String> {
        let ins = self.workflows.builder.as_ref()?.canvas.inspector.as_ref()?;
        Some(ins.title.read(cx).value().to_string())
    }

    /// The first thing wrong with the inspector's draft (what
    /// `wf-inspector-draft-error` shows), if anything.
    pub fn inspector_draft_error(&self, cx: &App) -> Option<String> {
        self.inspector_draft(cx)?.err()
    }

    fn inspector_dirty(&self, cx: &App) -> bool {
        let Some(b) = self.workflows.builder.as_ref() else {
            return false;
        };
        let Some(ins) = b.canvas.inspector.as_ref() else {
            return false;
        };
        match self.inspector_draft(cx) {
            Some(Ok((_, t, c))) => (t, c) != (ins.base.0.clone(), ins.clean.clone()),
            // A draft with an error is an edit in progress.
            Some(Err(_)) => true,
            None => false,
        }
    }

    // --- writes ---

    /// Runs a canvas write on the data thread: a failure shows in
    /// `wf-canvas-error`, and whatever happened the builder reads again. A
    /// built-in is read-only: nothing is sent.
    fn canvas_call<T: Send + 'static>(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
        call: impl FnOnce(&mut naru::core::Store) -> naru::core::Result<T> + Send + 'static,
        ok: impl FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
    ) {
        if self.canvas_read_only() {
            return;
        }
        let Some(id) = self.workflows.builder.as_ref().map(|b| b.id()) else {
            return;
        };
        if let Some(c) = self.canvas_mut() {
            c.error = None;
        }
        self.db_call(window, cx, call, move |this, done, window, cx| {
            let same = this.workflows.builder.as_ref().map(|b| b.id()) == Some(id);
            if same {
                match done {
                    Ok(v) => ok(this, v, window, cx),
                    Err(e) => {
                        if let Some(c) = this.canvas_mut() {
                            c.error = Some(e);
                            c.moved.clear();
                        }
                    }
                }
            }
            this.load_workflows(window, cx);
            cx.notify();
        });
    }

    fn set_canvas_error(&mut self, message: String, cx: &mut Context<Self>) {
        if let Some(c) = self.canvas_mut() {
            c.error = Some(message);
        }
        cx.notify();
    }

    /// A palette click: one `create_workflow_node` with the kind's default
    /// config at a free spot, then selected.
    pub(crate) fn add_node(
        &mut self,
        kind: WorkflowNodeKind,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(b) = self.workflows.builder.as_ref() else {
            return;
        };
        let (wid, count) = (b.id(), b.view().map_or(0, |v| v.nodes.len()));
        let (x, y) = free_spot(count, b.canvas.pan, b.canvas.zoom);
        self.canvas_call(
            window,
            cx,
            move |store| {
                let script = store.list_scripts(None)?.into_iter().next().map(|s| s.name);
                let agent = naru::core::library::effective_items(store, None)?
                    .into_iter()
                    .find(|i| i.kind == naru::core::LibraryKind::Agent)
                    .map(|i| i.name);
                let workflow = store
                    .list_workflows(None)?
                    .into_iter()
                    .find(|w| w.id != wid)
                    .map(|w| w.name);
                let config = m::default_config(
                    kind,
                    script.as_deref(),
                    agent.as_deref(),
                    workflow.as_deref(),
                );
                store.create_workflow_node(
                    wid,
                    &WorkflowNodeNew {
                        kind,
                        title: m::kind_info(kind).title.to_string(),
                        config: Some(config),
                        x: Some(x),
                        y: Some(y),
                    },
                )
            },
            |this, node, _, _| {
                if let Some(c) = this.canvas_mut() {
                    c.selection = Some(Selection::Node(node.id));
                }
            },
        );
    }

    /// The inspector's Save: one `update_workflow_node` of the title and the
    /// whole config. A refusal shows under the form and keeps the draft.
    pub(crate) fn save_inspector(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(Ok((id, title, config))) = self.inspector_draft(cx) else {
            return;
        };
        if self.canvas_read_only() || !self.inspector_dirty(cx) {
            return;
        }
        if let Some(i) = self.canvas_mut().and_then(|c| c.inspector.as_mut()) {
            if i.saving {
                return;
            }
            i.saving = true;
            i.error = None;
        }
        cx.notify();
        let (t, c) = (title.clone(), config.clone());
        self.db_call(
            window,
            cx,
            move |store| {
                store.update_workflow_node(
                    id,
                    WorkflowNodePatch {
                        title: Some(title),
                        config: Some(config),
                        ..WorkflowNodePatch::default()
                    },
                )
            },
            move |this, done, window, cx| {
                if let Some(i) = this
                    .canvas_mut()
                    .and_then(|c| c.inspector.as_mut())
                    .filter(|i| i.node == id)
                {
                    i.saving = false;
                    match done {
                        Ok(_) => {
                            i.clean = c.clone();
                            i.base = (t, c);
                        }
                        Err(e) => i.error = Some(e),
                    }
                }
                this.load_workflows(window, cx);
                cx.notify();
            },
        );
    }

    /// Adds (`add`) or removes a label of a parallel's `outputs` or a join's
    /// `inputs`: one node update, as the web does.
    fn edit_labels(
        &mut self,
        node: i64,
        key: &'static str,
        labels: Vec<String>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(n) = self
            .builder_view()
            .and_then(|v| v.nodes.iter().find(|n| n.id == node))
        else {
            return;
        };
        let mut config = n.config.clone();
        config[key] = json!(labels);
        self.canvas_call(
            window,
            cx,
            move |store| {
                store.update_workflow_node(
                    node,
                    WorkflowNodePatch {
                        config: Some(config),
                        ..WorkflowNodePatch::default()
                    },
                )
            },
            |_, _, _, _| {},
        );
    }

    fn delete_node(&mut self, id: i64, window: &Window, cx: &mut Context<Self>) {
        self.canvas_call(
            window,
            cx,
            move |store| store.delete_workflow_node(id),
            |this, _, _, _| {
                if let Some(c) = this.canvas_mut() {
                    c.selection = None;
                }
            },
        );
    }

    fn delete_edge(&mut self, id: i64, window: &Window, cx: &mut Context<Self>) {
        self.canvas_call(
            window,
            cx,
            move |store| store.delete_workflow_edge(id),
            |this, _, _, _| {
                if let Some(c) = this.canvas_mut() {
                    c.selection = None;
                }
            },
        );
    }

    /// Auto layout: `wf_model::auto_layout`, then one update per node that
    /// moved.
    pub(crate) fn auto_layout_nodes(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(view) = self.builder_view() else {
            return;
        };
        let positions = m::auto_layout(&view.nodes, &view.edges, &view.workflow.types);
        let moves: Vec<(i64, f64, f64)> = view
            .nodes
            .iter()
            .filter_map(|n| {
                let &(x, y) = positions.get(&n.id)?;
                (n.x != x || n.y != y).then_some((n.id, x, y))
            })
            .collect();
        if moves.is_empty() {
            return;
        }
        self.canvas_call(
            window,
            cx,
            move |store| {
                for (id, x, y) in moves {
                    store.update_workflow_node(
                        id,
                        WorkflowNodePatch {
                            x: Some(x),
                            y: Some(y),
                            ..WorkflowNodePatch::default()
                        },
                    )?;
                }
                Ok(())
            },
            |_, _, _, _| {},
        );
    }

    // --- selection and view ---

    fn select(&mut self, sel: Option<Selection>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(c) = self.canvas_mut() {
            c.selection = sel;
            c.error = None;
        }
        self.sync_canvas(window, cx);
    }

    /// Writes the open workflow's pan and zoom into the layout.
    fn save_view(&mut self) {
        let Some(b) = self.workflows.builder.as_ref() else {
            return;
        };
        let (id, c) = (b.id(), &b.canvas);
        let entry = json!({"tx": c.pan.0, "ty": c.pan.1, "scale": c.zoom});
        let panels = self
            .layout
            .panels
            .entry(VIEW_KEY.to_string())
            .or_insert_with(|| json!({}));
        panels[id.to_string()] = entry;
        self.save();
    }

    /// Zooms by `factor` about `at` (the stage's middle by default). A button
    /// (`settle` false) saves the view at once; the wheel fires many times, so
    /// it saves when the gesture has been still for [`WHEEL_SETTLE`]. A zoom
    /// that changed nothing (at its limit) does neither.
    pub(crate) fn zoom_by(
        &mut self,
        factor: f32,
        at: Option<Pt>,
        settle: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(c) = self.canvas_mut() else {
            return;
        };
        let (_, size) = c.stage();
        let at = at.unwrap_or((size.0 / 2., size.1 / 2.));
        let before = c.zoom;
        (c.pan, c.zoom) = zoom_about(c.pan, c.zoom, factor, at);
        if c.zoom == before {
            return;
        }
        cx.notify();
        if !settle {
            return self.save_view();
        }
        c.wheel += 1;
        let ticket = c.wheel;
        let id = self.workflows.builder.as_ref().map(|b| b.id());
        let executor = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            executor.timer(WHEEL_SETTLE).await;
            this.update(cx, |this, _| {
                let still = this
                    .workflows
                    .builder
                    .as_ref()
                    .is_some_and(|b| Some(b.id()) == id && b.canvas.wheel == ticket);
                if still {
                    this.save_view();
                }
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn zoom_fit(&mut self, cx: &mut Context<Self>) {
        let nodes = self.canvas_nodes();
        let types = self
            .builder_view()
            .map(|v| v.workflow.types.clone())
            .unwrap_or_default();
        let Some(c) = self.canvas_mut() else {
            return;
        };
        let boxes: Vec<(f32, f32, f32, f32)> = nodes
            .iter()
            .map(|n| {
                let g = m::card_geometry(n, &types);
                (n.x as f32, n.y as f32, g.w, g.h)
            })
            .collect();
        if boxes.is_empty() {
            (c.pan, c.zoom) = ((0., 0.), 1.);
        } else {
            let x0 = boxes.iter().map(|b| b.0).fold(f32::MAX, f32::min);
            let y0 = boxes.iter().map(|b| b.1).fold(f32::MAX, f32::min);
            let x1 = boxes.iter().map(|b| b.0 + b.2).fold(f32::MIN, f32::max);
            let y1 = boxes.iter().map(|b| b.1 + b.3).fold(f32::MIN, f32::max);
            let (_, mut size) = c.stage();
            if size.0 < 1. {
                size = (800., STAGE_H);
            }
            (c.pan, c.zoom) = fit_view((x0, y0, x1 - x0, y1 - y0), size);
        }
        self.save_view();
        cx.notify();
    }

    // --- the mouse ---

    fn card_down(&mut self, id: i64, pos: Pt, cx: &mut Context<Self>) {
        if let Some(c) = self.canvas_mut() {
            c.drag = Some(Drag::Card {
                id,
                from: pos,
                delta: (0., 0.),
                moved: false,
            });
        }
        cx.notify();
    }

    fn wire_down(&mut self, node: i64, handle: String, pos: Pt, cx: &mut Context<Self>) {
        if self.canvas_read_only() {
            return;
        }
        if let Some(c) = self.canvas_mut() {
            let cursor = c.rel(pos);
            c.drag = Some(Drag::Wire {
                node,
                handle,
                cursor,
            });
        }
        cx.notify();
    }

    fn background_down(&mut self, pos: Pt, cx: &mut Context<Self>) {
        if let Some(c) = self.canvas_mut() {
            c.drag = Some(Drag::Pan {
                from: pos,
                pan: c.pan,
                moved: false,
            });
        }
        cx.notify();
    }

    fn canvas_move(&mut self, pos: Pt, pressed: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(c) = self.canvas_mut() else {
            return;
        };
        if c.drag.is_none() {
            return;
        }
        // The button went up where nothing saw it: end the drag here.
        if !pressed {
            return self.canvas_up(pos, window, cx);
        }
        self.drag_to(pos);
        cx.notify();
    }

    /// Carries the open drag to `pos`.
    fn drag_to(&mut self, pos: Pt) {
        let read_only = self.canvas_read_only();
        let Some(c) = self.canvas_mut() else {
            return;
        };
        let cursor = c.rel(pos);
        match c.drag.as_mut() {
            Some(Drag::Pan { from, pan, moved }) => {
                let d = (pos.0 - from.0, pos.1 - from.1);
                *moved |= d.0.hypot(d.1) >= SLOP;
                if *moved {
                    c.pan = (pan.0 + d.0, pan.1 + d.1);
                }
            }
            // A built-in's card is not dragged: a press on it is a click.
            Some(Drag::Card { .. }) if read_only => {}
            Some(Drag::Card {
                from, delta, moved, ..
            }) => {
                let d = (pos.0 - from.0, pos.1 - from.1);
                *moved |= d.0.hypot(d.1) >= SLOP;
                *delta = d;
            }
            Some(Drag::Wire { cursor: at, .. }) => *at = cursor,
            None => {}
        }
    }

    fn canvas_up(&mut self, pos: Pt, window: &mut Window, cx: &mut Context<Self>) {
        // A release outside the stage is not seen by its move handler: the
        // drag ends where the pointer is.
        self.drag_to(pos);
        let nodes = self.canvas_nodes();
        let Some(c) = self.canvas_mut() else {
            return;
        };
        let Some(drag) = c.drag.take() else {
            return;
        };
        match drag {
            Drag::Pan { moved, .. } => {
                if moved {
                    self.save_view();
                } else {
                    self.select(None, window, cx);
                }
            }
            Drag::Card {
                id, moved: false, ..
            } => self.select(Some(Selection::Node(id)), window, cx),
            Drag::Card { id, .. } => {
                if self.canvas_read_only() {
                    cx.notify();
                    return;
                }
                // `nodes` holds the card where it was dropped: a pending
                // earlier drop and this drag's delta included.
                let Some(n) = nodes.iter().find(|n| n.id == id) else {
                    return;
                };
                let (x, y) = (n.x.round(), n.y.round());
                if let Some(c) = self.canvas_mut() {
                    c.moved.insert(id, (x, y));
                }
                self.canvas_call(
                    window,
                    cx,
                    move |store| {
                        store.update_workflow_node(
                            id,
                            WorkflowNodePatch {
                                x: Some(x),
                                y: Some(y),
                                ..WorkflowNodePatch::default()
                            },
                        )
                    },
                    |_, _, _, _| {},
                );
            }
            Drag::Wire { node, handle, .. } => {
                self.drop_wire(node, &handle, pos, &nodes, window, cx)
            }
        }
        cx.notify();
    }

    /// Finishes a wire: the target handle nearest the pointer, `plan_wire`'s
    /// verdict, then one `create_workflow_edge_kind`.
    fn drop_wire(
        &mut self,
        from: i64,
        handle: &str,
        pos: Pt,
        nodes: &[WorkflowNode],
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if self.canvas_read_only() {
            return;
        }
        let Some(b) = self.workflows.builder.as_ref() else {
            return;
        };
        let Some(view) = b.view() else {
            return;
        };
        let types = &view.workflow.types;
        let c = &b.canvas;
        let at = c.to_canvas(c.rel(pos));
        let radius = DROP_RADIUS / c.zoom;
        let hit = nodes
            .iter()
            .filter_map(|n| {
                let g = m::card_geometry(n, types);
                let (rx, ry) = (at.0 - n.x as f32, at.1 - n.y as f32);
                let h = g.handle_at(rx, ry, radius, Some(false))?;
                Some((n, h.id.clone(), (h.x - rx).hypot(h.y - ry)))
            })
            .min_by(|a, b| a.2.total_cmp(&b.2));
        let Some((to, to_handle, _)) = hit else {
            return;
        };
        let Some(src) = nodes.iter().find(|n| n.id == from) else {
            return;
        };
        match m::plan_wire(src, handle, to, &to_handle, &view.edges, types) {
            Err(why) => self.set_canvas_error(why, cx),
            Ok(w) => {
                let wid = b.id();
                self.canvas_call(
                    window,
                    cx,
                    move |store| {
                        store.create_workflow_edge_kind(
                            wid,
                            w.from_node,
                            w.to_node,
                            w.branch,
                            w.from_pin,
                            w.to_pin,
                            w.kind,
                        )
                    },
                    |_, _, _, _| {},
                );
            }
        }
    }
}

// --- rendering -------------------------------------------------------------------

/// A theme colour variable, on the app's theme.
fn var_color(var: &str, cx: &App) -> Hsla {
    let t = cx.theme();
    match var {
        "--red" => t.danger,
        "--green" => t.success,
        "--amber" => t.warning,
        "--violet" => t.blue,
        "--magenta" => t.magenta,
        "--cyan" => t.cyan,
        "--accent" | "--accent2" => t.primary,
        _ => t.muted_foreground,
    }
}

/// A `0 0 <blur>px <color>` glow.
fn glow(color: Hsla, blur: f32) -> gpui::BoxShadow {
    let mut s = gpui::BoxShadow::new(px(0.), px(0.), color);
    s.blur_radius = px(blur);
    s
}

/// A palette item's fill: the kind's `--wf-*` token (`.wf-kind-*`, App.css),
/// or, for a kind the web gives none, the plain button's cyan .08.
fn palette_fill(kind: WorkflowNodeKind, p: &crate::theme::Palette) -> Hsla {
    let w = &p.wf;
    match kind.as_str() {
        "trigger" => w.trigger,
        "schedule" => w.schedule,
        "prompt" => w.prompt,
        "agent" => w.agent,
        "comment" => w.comment,
        "cli" | "break" | "make" => w.cli,
        "script" => w.script,
        "branch" => w.branch,
        "decide" => w.decide,
        "output" => w.output,
        "switch" => w.switch,
        "task" => w.task,
        "http" | "notify" | "board" | "git" | "file" | "verify" => w.http,
        "parallel" | "join" | "delay" | "gate" | "trycatch" => w.flow,
        _ => p.button,
    }
}

struct EdgeDraw {
    id: i64,
    a: Pt,
    b: Pt,
    color: Hsla,
    width: f32,
    dashed: bool,
    pill: String,
    aria: String,
    selected: bool,
}

/// The canvas tab's body: palette, toolbar, stage and inspector.
pub fn render(main: &WeakEntity<Main>, state: &Main, cx: &App) -> AnyElement {
    let Some(b) = state.workflows.builder.as_ref() else {
        return muted("Loading…", cx).into_any_element();
    };
    let Some(view) = b.view() else {
        return muted("Loading…", cx).into_any_element();
    };
    let c = &b.canvas;
    let theme = cx.theme();
    let (border, muted_color) = (theme.border, theme.muted_foreground);
    let read_only = b.read_only();
    let types = &view.workflow.types;
    let nodes = state.canvas_nodes();
    let status = b.step_status();
    let handled = b.handled();
    let z = c.zoom;
    let pan = c.pan;

    // The palette (`.wf-palette`): a `--panel-raised` rail behind a hairline
    // edge, the NODES title, group heads and kind-tinted items.
    let pal = crate::theme::palette(cx).clone();
    let palette = div()
        .id("wf-palette-scroll")
        .w(px(PALETTE_W))
        .h(px(STAGE_H))
        .flex_none()
        .overflow_y_scroll()
        .px(crate::theme::tokens::SPACE_0_75)
        .py(crate::theme::tokens::SPACE_1)
        .bg(pal.panel_raised)
        .border_r_1()
        .border_color(pal.hairline)
        .flex()
        .flex_col()
        .gap(crate::theme::tokens::SPACE_0_5)
        .child(
            div()
                .mb(crate::theme::tokens::SPACE_0_25)
                .text_size(px(11.2))
                .text_color(muted_color)
                .line_height(gpui::relative(1.5))
                .child("N O D E S"),
        )
        .children(m::PALETTE_GROUPS.iter().map(|(name, kinds)| {
            div()
                .flex()
                .flex_col()
                .gap(crate::theme::tokens::SPACE_0_5)
                .child(
                    label(
                        &format!("wf-palette-group-{}", name.to_lowercase()),
                        name.to_string(),
                    )
                    .py(px(2.4))
                    .text_size(crate::theme::tokens::TEXT_XS)
                    .line_height(gpui::relative(1.5))
                    .text_color(muted_color),
                )
                .children(kinds.iter().map(|&kind| {
                    let info = m::kind_info(kind);
                    let fill = palette_fill(kind, &pal);
                    tagged(format!("wf-palette-{}", kind.as_str()), info.label)
                        .flex_none()
                        .px(px(9.6))
                        .py(crate::theme::tokens::SPACE_0_5)
                        .rounded(crate::theme::tokens::RADIUS_SM)
                        .bg(fill)
                        .text_color(pal.text_h)
                        .text_size(crate::theme::tokens::TEXT_BUTTON)
                        .font_weight(crate::theme::tokens::WEIGHT_BUTTON)
                        .line_height(gpui::relative(1.5))
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .when(read_only, |d| d.opacity(0.5))
                        .when(!read_only, |d| {
                            d.cursor_grab().hover(move |s| s.bg(fill.opacity(0.85)))
                        })
                        .children(crate::icons::Glyph::for_kind(kind).map(|g| g.icon(14.4)))
                        .child(info.label)
                        .on_click(act(main, move |m, window, cx| m.add_node(kind, window, cx)))
                }))
        }));

    // The toolbar.
    let toolbar = div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_1()
        .child(
            button("wf-zoom-out".to_string(), "−", false, true, cx)
                .on_click(act(main, |m, _, cx| {
                    m.zoom_by(1. / ZOOM_STEP, None, false, cx)
                })),
        )
        .child(label("wf-zoom", format!("{}%", (z * 100.).round() as i64)).w(px(44.)))
        .child(
            button("wf-zoom-in".to_string(), "+", false, true, cx)
                .on_click(act(main, |m, _, cx| m.zoom_by(ZOOM_STEP, None, false, cx))),
        )
        .child(
            // React Flow's fit-view control: its icon and title, the
            // accessible label still `fit`.
            crate::theme::button(
                crate::panels::tip(tagged("wf-zoom-fit".to_string(), "fit"), "Fit View"),
                false,
                true,
                cx,
            )
            .flex_none()
            .child(crate::icons::Glyph::FitView.icon(14.))
            .on_click(act(main, |m, _, cx| m.zoom_fit(cx))),
        )
        .child(
            button(
                "wf-auto-layout".to_string(),
                "Auto layout",
                false,
                !read_only,
                cx,
            )
            .on_click(act(main, |m, window, cx| m.auto_layout_nodes(window, cx))),
        )
        .children(
            c.error
                .clone()
                .map(|e| error_label("wf-canvas-error", e, cx)),
        );

    // Edges, painted under the cards.
    let node_of = |id: i64| nodes.iter().find(|n| n.id == id);
    let mut edges: Vec<EdgeDraw> = Vec::new();
    for e in &view.edges {
        let (Some(from), Some(to)) = (node_of(e.from_node), node_of(e.to_node)) else {
            continue;
        };
        let (a, bb) = m::edge_endpoints(e, from, to, types);
        let sc = |p: (f32, f32)| (pan.0 + p.0 * z, pan.1 + p.1 * z);
        let handles = m::edge_handles(e, Some(from), Some(to), types);
        let failure = e.branch.as_deref() == Some(m::FAILURE_BRANCH);
        let data = e.kind == WorkflowEdgeKind::Data;
        let color = if failure {
            theme.danger
        } else if data {
            let ty = handles.source_handle.as_deref().and_then(|h| {
                m::card_geometry(from, types)
                    .handle(h, true)
                    .and_then(|h| h.ty.clone())
            });
            ty.map_or(muted_color, |t| var_color(m::pin_color_var(&t), cx))
        } else {
            theme.foreground.opacity(0.7)
        };
        let selected = c.selection == Some(Selection::Edge(e.id));
        let kind_word = if data { "data" } else { "exec" };
        edges.push(EdgeDraw {
            id: e.id,
            a: sc(a),
            b: sc(bb),
            color: if selected { theme.primary } else { color },
            width: (if data { 1.2 } else { 2.2 }) + if selected { 1. } else { 0. },
            dashed: failure,
            pill: e.branch.clone().unwrap_or_default(),
            aria: format!(
                "{} → {} ({})",
                from.title,
                to.title,
                e.branch.as_deref().unwrap_or(kind_word)
            ),
            selected,
        });
    }
    let strokes: Vec<(Vec<Pt>, Hsla, f32, bool)> = edges
        .iter()
        .map(|e| (bezier(e.a, e.b, z), e.color, e.width, e.dashed))
        .chain(match &c.drag {
            Some(Drag::Wire {
                node,
                handle,
                cursor,
            }) => node_of(*node)
                .and_then(|n| {
                    let g = m::card_geometry(n, types);
                    let h = g.handle(handle, true)?;
                    Some((
                        pan.0 + (n.x as f32 + h.x) * z,
                        pan.1 + (n.y as f32 + h.y) * z,
                    ))
                })
                .map(|a| (bezier(a, *cursor, z), theme.primary, 2., true)),
            _ => None,
        })
        .collect();
    let bounds_cell = c.bounds.clone();
    let wires = canvas(
        move |bounds, _, _| bounds_cell.set(bounds),
        move |bounds, (), window, _| {
            for (points, color, width, dashed) in &strokes {
                let mut path = PathBuilder::stroke(px(*width));
                if *dashed {
                    path = path.dash_array(&[px(6.), px(4.)]);
                }
                for (i, p) in points.iter().enumerate() {
                    let at = point(bounds.origin.x + px(p.0), bounds.origin.y + px(p.1));
                    if i == 0 {
                        path.move_to(at);
                    } else {
                        path.line_to(at);
                    }
                }
                if let Ok(path) = path.build() {
                    window.paint_path(path, *color);
                }
            }
        },
    )
    .absolute()
    .size_full();

    // The cards: comments first, so they sit behind everything.
    let mut ordered: Vec<&WorkflowNode> = nodes.iter().collect();
    ordered.sort_by_key(|n| n.kind != WorkflowNodeKind::Comment);
    let cards = ordered.into_iter().map(|n| {
        let word = status_word(status.get(&n.id).copied(), handled.contains(&n.id));
        card(
            main,
            n,
            types,
            c,
            word,
            status.get(&n.id).copied(),
            handled.contains(&n.id),
            cx,
        )
    });

    let pills = edges.iter().map(|e| {
        let mid = ((e.a.0 + e.b.0) / 2., (e.a.1 + e.b.1) / 2.);
        let id = e.id;
        let w = (e.pill.chars().count() as f32 * 7. + 12.).max(16.);
        let on = e.selected;
        tagged(format!("wf-edge-{id}"), e.aria.clone())
            .absolute()
            .left(px(mid.0 - w / 2.))
            .top(px(mid.1 - 8.))
            .w(px(w))
            .h(px(16.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(theme.radius)
            .border_1()
            .border_color(if on { theme.primary } else { border })
            .bg(crate::theme::palette(cx).bg)
            .text_size(px(10.))
            .child(if e.pill.is_empty() {
                "·".to_string()
            } else {
                e.pill.clone()
            })
            .on_mouse_down(MouseButton::Left, {
                let main = main.clone();
                move |_: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    main.update(cx, |m, cx| m.select(Some(Selection::Edge(id)), window, cx))
                        .ok();
                }
            })
    });

    let (m_down, m_move, m_up, m_out, m_wheel) = (
        main.clone(),
        main.clone(),
        main.clone(),
        main.clone(),
        main.clone(),
    );
    let stage = div()
        .id("wf-stage")
        .debug_selector(|| "wf-stage".to_string())
        .relative()
        .flex_1()
        .min_w(px(0.))
        .h(px(STAGE_H))
        .overflow_hidden()
        .on_mouse_down(MouseButton::Left, move |e: &MouseDownEvent, _, cx| {
            let pos = pt_of(e.position);
            m_down.update(cx, |m, cx| m.background_down(pos, cx)).ok();
        })
        .on_mouse_move(move |e: &MouseMoveEvent, window, cx| {
            let (pos, pressed) = (
                pt_of(e.position),
                e.pressed_button == Some(MouseButton::Left),
            );
            m_move
                .update(cx, |m, cx| m.canvas_move(pos, pressed, window, cx))
                .ok();
        })
        .on_mouse_up(MouseButton::Left, move |e: &MouseUpEvent, window, cx| {
            let pos = pt_of(e.position);
            m_up.update(cx, |m, cx| m.canvas_up(pos, window, cx)).ok();
        })
        .on_mouse_up_out(MouseButton::Left, move |e: &MouseUpEvent, window, cx| {
            let pos = pt_of(e.position);
            m_out.update(cx, |m, cx| m.canvas_up(pos, window, cx)).ok();
        })
        .on_scroll(move |e: &ScrollEvent, _, cx| {
            let dy = f32::from(e.delta.pixel_delta(px(20.)).y);
            let pos = pt_of(e.position);
            cx.stop_propagation();
            m_wheel
                .update(cx, |m, cx| {
                    let at = m.workflows.builder.as_ref().map(|b| b.canvas.rel(pos));
                    m.zoom_by((-dy * 0.004).exp(), at, true, cx)
                })
                .ok();
        })
        .child(wires)
        .children(cards)
        .children(pills)
        .children(c.output.and_then(|nid| {
            let n = nodes.iter().find(|n| n.id == nid)?;
            Some(output_panel(
                main,
                &n.title,
                m::step_output(b.run(), nid),
                c,
                cx,
            ))
        }));

    let (inspector, dialog) = match inspector(main, state, cx) {
        Some((column, dialog)) => (Some(column), dialog),
        None => (None, None),
    };
    group("wf-canvas", "Canvas")
        .relative()
        .flex()
        .flex_col()
        .gap_2()
        .child(toolbar)
        .child(
            div()
                .flex()
                .gap_2()
                .child(
                    // `.workflow-canvas`: one `--panel` box, r-lg, `--ring`.
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .flex()
                        .overflow_hidden()
                        .rounded(crate::theme::tokens::RADIUS_LG)
                        .bg(pal.panel)
                        .border_1()
                        .border_color(pal.ring)
                        .child(palette)
                        .child(stage),
                )
                .children(inspector),
        )
        .children(dialog)
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn card(
    main: &WeakEntity<Main>,
    n: &WorkflowNode,
    types: &[naru::core::WorkflowType],
    c: &Canvas,
    status_text: Option<String>,
    status: Option<WorkflowStepStatus>,
    handled: bool,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let p = crate::theme::palette(cx).clone();
    let z = c.zoom;
    let s = |v: f32| px(v * z);
    let g = m::card_geometry(n, types);
    let id = n.id;
    let selected = c.selection == Some(Selection::Node(id));
    let tint = var_color(m::kind_color_var(n.kind), cx);
    let ring = match (status, handled) {
        (Some(WorkflowStepStatus::Failed), true) => Some(theme.warning),
        (Some(WorkflowStepStatus::Failed), false) => Some(theme.danger),
        (Some(WorkflowStepStatus::Ok), _) => Some(theme.success),
        (Some(WorkflowStepStatus::Running), _) => Some(theme.warning),
        _ => None,
    };
    let has_icon = crate::icons::Glyph::for_kind(n.kind).is_some();
    let kind = n.kind.as_str();
    let aria = match &status_text {
        Some(w) => format!("{} · {kind} · {w}", n.title),
        None => format!("{} · {kind}", n.title),
    };
    let comment = n.kind == WorkflowNodeKind::Comment;
    let summary = m::summarize(n.kind, &n.config);
    let handles = g.handles.iter().map(|h| {
        let r = (HANDLE_R * z).max(6.);
        let color = match h.role {
            m::HandleRole::Failure => theme.danger,
            m::HandleRole::DataIn | m::HandleRole::DataOut => {
                h.ty.as_deref().map_or(theme.muted_foreground, |t| {
                    var_color(m::pin_color_var(t), cx)
                })
            }
            m::HandleRole::Exit => theme.blue,
            _ => theme.muted_foreground,
        };
        let (source, hid) = (h.source, h.id.clone());
        let handle = tagged(
            format!("wf-node-{id}-handle-{hid}"),
            format!(
                "{} {}",
                if source { "out" } else { "in" },
                if h.label.is_empty() { &hid } else { &h.label }
            ),
        )
        .absolute()
        .left(s(h.x) - px(r))
        .top(s(h.y) - px(r))
        .w(px(r * 2.))
        .h(px(r * 2.))
        .rounded_full()
        .border_1()
        .border_color(crate::theme::palette(cx).bg)
        .bg(color)
        .on_mouse_down(MouseButton::Left, {
            let main = main.clone();
            move |e: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                if source {
                    let (pos, hid) = (pt_of(e.position), hid.clone());
                    main.update(cx, |m, cx| m.wire_down(id, hid, pos, cx)).ok();
                }
            }
        });
        // `.wf-pin-name`: the name, then its type in mono (`.wf-pin-chip`);
        // the failure exit's name is red mono.
        let failure = h.role == m::HandleRole::Failure;
        let ty = h.ty.clone().filter(|t| t != "any");
        let text = (!h.label.is_empty()).then(|| {
            let t = div()
                .absolute()
                .top(s(h.y - 9.))
                .h(s(18.))
                .flex()
                .items_baseline()
                .gap(px(4.8 * z))
                .whitespace_nowrap()
                .text_size(px(10. * z))
                .text_color(if failure { p.red } else { p.text_h })
                .when(failure, |d| d.font_family(crate::theme::tokens::FONT_MONO))
                .child(h.label.clone())
                .children(ty.map(|t| {
                    div()
                        .font_family(crate::theme::tokens::FONT_MONO)
                        .text_size(px(10.56 * z))
                        .text_color(p.muted.opacity(0.85))
                        .child(t)
                }));
            if source {
                t.right(px(r + 3.))
            } else {
                t.left(px(r + 3.))
            }
        });
        div().child(handle).children(text)
    });
    let mut root = group(&format!("wf-node-{id}"), &aria)
        .absolute()
        .left(px(c.pan.0 + n.x as f32 * z))
        .top(px(c.pan.1 + n.y as f32 * z))
        .w(s(g.w))
        .h(s(g.h))
        .rounded(crate::theme::tokens::RADIUS_MD)
        .bg(if comment { tint.opacity(0.12) } else { p.panel })
        .when(selected, |d| d.shadow(vec![glow(p.cyan.opacity(0.3), 16.)]))
        .when(status == Some(WorkflowStepStatus::Skipped), |d| {
            d.opacity(0.5)
        })
        .on_mouse_down(MouseButton::Left, {
            let main = main.clone();
            move |e: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                let pos = pt_of(e.position);
                main.update(cx, |m, cx| m.card_down(id, pos, cx)).ok();
            }
        });
    root = root
        .child(
            div()
                .absolute()
                .left_0()
                .top_0()
                .w_full()
                .h(s(30.))
                // `.wf-node-head`: color-mix(kind 28%, --panel) over a 2px
                // `--cyan` rule.
                .bg(p.panel.blend(tint.opacity(0.28)))
                .border_b(px(2.))
                .border_color(p.cyan)
                .rounded_t(crate::theme::tokens::RADIUS_MD),
        )
        .children(crate::icons::Glyph::for_kind(n.kind).map(|glyph| {
            // `.wf-node-icon` before the title, a .4rem gap.
            div()
                .absolute()
                .left(s(14.))
                .top_0()
                .h(s(30.))
                .flex()
                .items_center()
                .text_color(p.text_h)
                .child(glyph.icon(12. * z))
        }))
        .child(
            tagged(format!("wf-node-{id}-title"), n.title.clone())
                .role(gpui::Role::Label)
                .child(n.title.to_uppercase())
                .absolute()
                .left(s(if has_icon { 32.4 } else { 14. }))
                .top_0()
                .w(s(g.w
                    - if comment { 28. } else { 96. }
                    - if has_icon { 18.4 } else { 0. }))
                .h(s(30.))
                .flex()
                .items_center()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_size(px(10.88 * z))
                .font_weight(crate::theme::tokens::WEIGHT_HEADING)
                .text_color(p.text_h),
        )
        .children(status_text.map(|w| {
            label(&format!("wf-node-{id}-status"), w)
                .absolute()
                .right(s(14.))
                .top_0()
                .h(s(30.))
                .flex()
                .items_center()
                .whitespace_nowrap()
                .text_size(px(10. * z))
                .text_color(ring.unwrap_or(theme.muted_foreground))
        }))
        .child(
            label(&format!("wf-node-{id}-summary"), summary)
                .absolute()
                .left(s(14.))
                .top(s(30.))
                .w(s(g.w - 28.))
                .h(s(24.))
                .flex()
                .items_center()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_size(px(11.52 * z))
                .text_color(p.muted),
        )
        // `.wf-node-output`: a pill under the summary of a cli or script
        // card in a shown run, pressed while its panel is open.
        .children((status.is_some() && m::has_output_panel(n.kind)).then(|| {
            let open = c.output == Some(id);
            let main = main.clone();
            crate::panels::tip(
                tagged(
                    format!("wf-node-output-{id}"),
                    format!("Output of {}", n.title),
                ),
                "Show this node's stdout and stderr",
            )
            .absolute()
            .left(s(14.))
            .top(s(g.h - 26.))
            .h(s(18.))
            .px(s(8.))
            .flex()
            .items_center()
            .rounded_full()
            .border_1()
            .border_color(if open {
                p.cyan
            } else {
                gpui::transparent_black()
            })
            .font_family(crate::theme::tokens::FONT_MONO)
            .text_size(px(10.88 * z))
            .text_color(if open { p.text_h } else { p.muted })
            .child("output")
            .on_mouse_down(MouseButton::Left, move |_: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                main.update(cx, |m, cx| m.toggle_output(id, cx)).ok();
            })
        }))
        // The ring is an overlay, not the card's own border: a border would
        // offset every absolutely placed child (the handles) by its width.
        .child(
            div()
                .absolute()
                .left_0()
                .top_0()
                .size_full()
                .rounded(crate::theme::tokens::RADIUS_MD)
                .border(px(if selected || ring.is_some() { 2. } else { 1. }))
                .border_color(if selected {
                    p.cyan
                } else {
                    ring.unwrap_or(p.ring)
                })
                .when(!selected && ring.is_none(), |d| {
                    let bright = p.border_bright;
                    d.hover(move |s| s.border_color(bright))
                }),
        )
        .children(handles);
    root.into_any_element()
}

/// The inspector column of the selection, if any, and the dialog over the
/// canvas when the node editor is expanded (the column is then an empty
/// placeholder, so the stage keeps its width).
fn inspector(
    main: &WeakEntity<Main>,
    state: &Main,
    cx: &App,
) -> Option<(AnyElement, Option<AnyElement>)> {
    let b = state.workflows.builder.as_ref()?;
    let c = &b.canvas;
    let view = b.view()?;
    let theme = cx.theme();
    let (border, muted_color) = (theme.border, theme.muted_foreground);
    let read_only = b.read_only();
    // The fields scroll; the error line and Save / delete stay below them.
    let shell = |body: AnyElement, footer: Option<AnyElement>| {
        div()
            .w(px(INSPECTOR_W))
            .h(px(STAGE_H))
            .flex_none()
            .flex()
            .flex_col()
            .rounded(theme.radius)
            .border_1()
            .border_color(border)
            .child(
                div()
                    .id("wf-inspector-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(
                        group("wf-inspector", "Inspector")
                            .p_2()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(body),
                    ),
            )
            .children(footer.map(|f| {
                div()
                    .flex_none()
                    .p_2()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .border_t_1()
                    .border_color(border)
                    .child(f)
            }))
            .into_any_element()
    };
    match c.selection? {
        Selection::Edge(id) => {
            let e: &WorkflowEdge = view.edges.iter().find(|e| e.id == id)?;
            let title = |n: i64| {
                view.nodes
                    .iter()
                    .find(|x| x.id == n)
                    .map_or_else(|| format!("node {n}"), |x| x.title.clone())
            };
            let text = format!(
                "{} → {} · {}{}",
                title(e.from_node),
                title(e.to_node),
                if e.kind == WorkflowEdgeKind::Data {
                    "data"
                } else {
                    "exec"
                },
                e.branch
                    .as_deref()
                    .map(|b| format!(" · {b}"))
                    .unwrap_or_default()
            );
            Some((
                shell(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(label("wf-inspector-edge", text))
                        .children((!read_only).then(|| {
                            button(
                                "wf-inspector-edge-delete".to_string(),
                                "delete edge",
                                false,
                                true,
                                cx,
                            )
                            .on_click(act(main, move |m, window, cx| {
                                m.delete_edge(id, window, cx)
                            }))
                        }))
                        .into_any_element(),
                    None,
                ),
                None,
            ))
        }
        Selection::Node(id) => {
            let node = view.nodes.iter().find(|n| n.id == id)?;
            let ins = c.inspector.as_ref().filter(|i| i.node == id)?;
            let draft = state.inspector_draft(cx);
            let draft_error = match &draft {
                Some(Err(e)) => Some(e.clone()),
                _ => None,
            };
            let dirty = state.inspector_dirty(cx);
            let savable = !read_only && dirty && draft_error.is_none() && !ins.saving;
            let tag = ins.kind;
            let types = &view.workflow.types;
            let refs = &c.refs;
            let specs = m::visible_fields(tag, &ins.cfg);
            let expanded = c.expanded;
            let big = m::big_field(tag);
            // The hint of the first visible declaration of an id.
            let rows = specs.iter().enumerate().filter_map(|(at, spec)| {
                if specs[..at].iter().any(|p| p.id == spec.id) {
                    return None;
                }
                // The expanded editor shows its long field in the main pane.
                if expanded && big.is_some_and(|b| b.0 == spec.id) {
                    return None;
                }
                Some(field_row(
                    main,
                    spec,
                    &ins.cfg,
                    &ins.rows,
                    &ins.edits,
                    refs,
                    types,
                    node.workflow_id,
                    read_only,
                    cx,
                ))
            });
            let generic_rows = ins.generic.iter().map(|g| {
                let fid = format!("wf-inspector-field-{}", g.key);
                let control: AnyElement = match g.kind {
                    m::FieldKind::Bool => {
                        let key = g.key.clone();
                        let on = m::config_at(&ins.cfg, &g.key)
                            .and_then(Value::as_bool)
                            .unwrap_or(false);
                        switch(&fid, &g.key, on, cx)
                            .on_click(act(main, move |m, window, cx| {
                                m.edit_cfg(window, cx, |c| m::apply_flag(c, &key, !on))
                            }))
                            .into_any_element()
                    }
                    m::FieldKind::Text if m::choices(tag, &g.key).is_some() => {
                        let chosen = m::config_at(&ins.cfg, &g.key)
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        group(&fid, &g.key)
                            .flex()
                            .flex_wrap()
                            .gap_1()
                            .children(m::choices(tag, &g.key).unwrap_or(&[]).iter().map(|&opt| {
                                let key = g.key.clone();
                                button(format!("{fid}-{opt}"), opt, chosen == opt, !read_only, cx)
                                    .on_click(act(main, move |m, window, cx| {
                                        m.edit_cfg(window, cx, |c| m::apply_choice(c, &key, opt))
                                    }))
                            }))
                            .into_any_element()
                    }
                    _ => match ins
                        .rows
                        .iter()
                        .find(|r| r.generic.is_some() && r.id == g.key)
                    {
                        Some(FieldRow {
                            ctl: Ctl::Line(i), ..
                        }) => line_input(&fid, &g.key, i).into_any_element(),
                        Some(FieldRow {
                            ctl: Ctl::Area(a), ..
                        }) => textarea(&fid, &g.key, a).into_any_element(),
                        None => div().into_any_element(),
                    },
                };
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(label(&format!("{fid}-name"), g.key.clone()).text_color(muted_color))
                    .child(control)
            });
            // Parallel outputs / join inputs: labels with add and remove.
            let labels_block = match node.kind {
                WorkflowNodeKind::Parallel => Some((
                    "output",
                    "outputs",
                    m::parallel_outputs(&node.config),
                    m::used_output_labels(&view.edges, id, &m::parallel_outputs(&node.config)),
                )),
                WorkflowNodeKind::Join => Some((
                    "input",
                    "inputs",
                    m::join_inputs(&node.config),
                    m::used_input_labels(&view.edges, id, &m::join_inputs(&node.config)),
                )),
                _ => None,
            }
            .map(|(what, key, labels, used)| {
                let rm = labels.clone();
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        label(&format!("wf-inspector-{what}s"), format!("{what}s"))
                            .text_color(muted_color),
                    )
                    .children(labels.iter().map(|l| {
                        let removable = !read_only && m::can_remove_output(&labels, &used, l);
                        let (l2, rm2) = (l.clone(), rm.clone());
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(label(&format!("wf-inspector-{what}-{l}"), l.clone()))
                            .children(removable.then(|| {
                                button(
                                    format!("wf-inspector-remove-{what}-{l}"),
                                    "×",
                                    false,
                                    true,
                                    cx,
                                )
                                .on_click(act(
                                    main,
                                    move |m, window, cx| {
                                        let left: Vec<String> =
                                            rm2.iter().filter(|x| **x != l2).cloned().collect();
                                        m.edit_labels(id, key, left, window, cx)
                                    },
                                ))
                            }))
                    }))
                    .children(
                        (!read_only && (what == "output" || labels.len() < MAX_INPUTS)).then(
                            || {
                                let mut next = labels.clone();
                                next.push(m::next_output_label(&labels));
                                button(
                                    format!("wf-inspector-add-{what}"),
                                    &format!("+ {what}"),
                                    false,
                                    true,
                                    cx,
                                )
                                .on_click(act(
                                    main,
                                    move |m, window, cx| {
                                        m.edit_labels(id, key, next.clone(), window, cx)
                                    },
                                ))
                            },
                        ),
                    )
            });
            // Wired by data.
            let wired = m::data_inputs(node, &view.edges, &view.nodes);
            let wired_block = (!wired.is_empty()).then(|| {
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        label("wf-inspector-wired", "wired by data".into()).text_color(muted_color),
                    )
                    .children(wired.iter().enumerate().map(|(i, d)| {
                        let note = if d.shadowed {
                            " (ignored: filled by an earlier wire)"
                        } else if d.feeds_input {
                            " (replaces the input text)"
                        } else {
                            ""
                        };
                        label(
                            &format!("wf-inspector-data-{i}"),
                            format!("{} ← {}.{}{note}", d.pin, d.from, d.from_pin),
                        )
                    }))
            });
            let info = m::kind_info(node.kind);
            let pal = crate::theme::palette(cx).clone();
            let icon_btn = |id: &str, aria: &str, glyph: &str| {
                crate::theme::button(
                    crate::panels::tip(tagged(id.to_string(), aria.to_string()), aria.to_string()),
                    false,
                    true,
                    cx,
                )
                .flex_none()
                .child(glyph.to_string())
            };
            let head = div()
                .flex()
                .items_center()
                .gap(px(4.))
                .children(
                    crate::icons::Glyph::for_kind(node.kind)
                        .map(|g| g.icon(14.).text_color(muted_color)),
                )
                .child(
                    label("wf-inspector-kind", node.kind.as_str().to_string())
                        .text_color(muted_color),
                )
                .child(label("wf-inspector-id", format!("#{id}")).text_color(muted_color))
                .child(div().flex_1())
                .children(if expanded {
                    vec![
                        icon_btn("wf-inspector-collapse", "Collapse editor", "\u{2921}")
                            .on_click(act(main, |m, _, cx| m.set_expanded(false, cx))),
                    ]
                } else {
                    vec![
                        icon_btn("wf-inspector-expand", "Expand editor", "\u{2922}")
                            .on_click(act(main, |m, _, cx| m.set_expanded(true, cx))),
                        icon_btn("wf-inspector-close", "Close editor", "\u{2715}")
                            .on_click(act(main, |m, window, cx| m.select(None, window, cx))),
                    ]
                });
            let fields = div()
                .flex()
                .flex_col()
                .gap_2()
                .child(line_input("wf-inspector-title", "Title", &ins.title))
                .children(
                    c.refs_error
                        .clone()
                        .map(|e| error_label("wf-inspector-refs-error", e, cx)),
                )
                .children(rows)
                .children(generic_rows)
                .children(labels_block)
                .children(wired_block)
                .into_any_element();
            let footer = div()
                .flex()
                .flex_col()
                .gap_2()
                .children(
                    draft_error
                        .clone()
                        .map(|e| error_label("wf-inspector-draft-error", e, cx)),
                )
                .children(
                    ins.error
                        .clone()
                        .map(|e| error_label("wf-inspector-error", e, cx)),
                )
                .child(
                    div()
                        .flex()
                        .gap_1()
                        .children((!read_only).then(|| {
                            button("wf-inspector-save".to_string(), "Save", false, savable, cx)
                                .on_click(act(main, |m, window, cx| m.save_inspector(window, cx)))
                        }))
                        .children((!read_only).then(|| {
                            button(
                                "wf-inspector-delete".to_string(),
                                "delete node",
                                false,
                                true,
                                cx,
                            )
                            .on_click(act(main, move |m, window, cx| {
                                m.delete_node(id, window, cx)
                            }))
                        }))
                        .children(expanded.then(|| {
                            button(
                                "wf-inspector-collapse-foot".to_string(),
                                "collapse",
                                false,
                                true,
                                cx,
                            )
                            .on_click(act(main, |m, _, cx| m.set_expanded(false, cx)))
                        })),
                )
                .into_any_element();
            if !expanded {
                return Some((
                    shell(
                        div()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(head)
                            .child(fields)
                            .into_any_element(),
                        Some(footer),
                    ),
                    None,
                ));
            }
            // The dialog: the fields and the pins on the left, the long field
            // big in the main pane, the actions below. The column keeps its
            // width so the stage does not jump; the dialog covers the canvas.
            let pins = m::pins_of(node, types);
            let pin_rows = pins
                .inputs
                .iter()
                .map(|p| ("in", p))
                .chain(pins.outputs.iter().map(|p| ("out", p)))
                .map(|(dir, p)| {
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .w(px(8.))
                                .h(px(8.))
                                .rounded_full()
                                .bg(var_color(m::pin_color_var(&p.ty), cx)),
                        )
                        .child(label(
                            &format!("wf-inspector-pin-{dir}-{}", p.name),
                            format!("{} {dir} \u{b7} {}", p.name, p.ty),
                        ))
                });
            let main_pane = match big {
                Some((field, text)) => {
                    let fid = format!("wf-inspector-field-{field}");
                    let ctl = ins
                        .rows
                        .iter()
                        .find(|r| r.generic.is_none() && r.id == field)
                        .map(|r| r.ctl.clone());
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            label("wf-inspector-big-label", text.to_string())
                                .text_color(muted_color),
                        )
                        .children(ctl.map(|ctl| match ctl {
                            Ctl::Area(a) => {
                                let sel = fid.clone();
                                div()
                                    .debug_selector(move || sel)
                                    .child(
                                        Textarea::new(&a)
                                            .accessibility_id(fid)
                                            .aria_label(text.to_string())
                                            .h(px(STAGE_H - 150.)),
                                    )
                                    .into_any_element()
                            }
                            Ctl::Line(i) => line_input(&fid, text, &i).into_any_element(),
                        }))
                }
                None => div().child(muted(
                    "This node has no long text to edit; use the fields on the left.",
                    cx,
                )),
            };
            let dialog = group("wf-inspector-dialog", &format!("Edit {} node", info.label))
                .on_mouse_down(MouseButton::Left, |_: &MouseDownEvent, _, cx| {
                    cx.stop_propagation()
                })
                .size_full()
                .flex()
                .flex_col()
                .rounded(theme.radius)
                .border_1()
                .border_color(border)
                .bg(pal.panel)
                .child(div().p_2().border_b_1().border_color(border).child(head))
                .child(
                    div()
                        .flex()
                        .flex_1()
                        .min_h_0()
                        .child(
                            group("wf-inspector-dialog-side", "Fields")
                                .w(px(INSPECTOR_W))
                                .flex_none()
                                .h_full()
                                .overflow_y_scroll()
                                .p_2()
                                .border_r_1()
                                .border_color(border)
                                .flex()
                                .flex_col()
                                .gap_2()
                                .child(fields)
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap_1()
                                        .child(
                                            label("wf-inspector-pins", "pins".to_string())
                                                .text_color(muted_color),
                                        )
                                        .children(pin_rows),
                                ),
                        )
                        .child(div().flex_1().min_w_0().p_2().child(main_pane)),
                )
                .child(div().p_2().border_t_1().border_color(border).child(footer));
            let backdrop = {
                let main = main.clone();
                div()
                    .id("wf-inspector-backdrop")
                    .absolute()
                    .inset_0()
                    .occlude()
                    .p_4()
                    .bg(pal.bg.opacity(0.75))
                    .on_mouse_down(MouseButton::Left, move |_: &MouseDownEvent, _, cx| {
                        main.update(cx, |m, cx| m.set_expanded(false, cx)).ok();
                    })
                    .child(dialog)
            };
            Some((
                div()
                    .w(px(INSPECTOR_W))
                    .h(px(STAGE_H))
                    .flex_none()
                    .into_any_element(),
                Some(backdrop.into_any_element()),
            ))
        }
    }
}

/// What a button row does with the value pressed.
type Pick = Rc<dyn Fn(&mut Main, &mut Window, &mut Context<Main>, &str)>;

/// One typed field: its name, its control and its hint.
#[allow(clippy::too_many_arguments)]
fn field_row(
    main: &WeakEntity<Main>,
    spec: &'static m::FieldSpec,
    cfg: &Value,
    rows: &[FieldRow],
    edits: &[RowEdit],
    refs: &m::Refs,
    types: &[naru::core::WorkflowType],
    workflow: i64,
    read_only: bool,
    cx: &App,
) -> AnyElement {
    let muted_color = cx.theme().muted_foreground;
    let fid = format!("wf-inspector-field-{}", spec.id);
    let wrap = group(&format!("wf-inspector-field-{}-row", spec.id), spec.label)
        .flex()
        .flex_col()
        .gap_1();
    let hint = |text: String| {
        label(&format!("wf-inspector-field-{}-hint", spec.id), text)
            .text_color(muted_color)
            .text_size(TEXT_HINT)
    };
    let name = |wrap: gpui::Stateful<gpui::Div>| {
        if spec.label.is_empty() {
            wrap
        } else {
            wrap.child(
                label(&format!("{fid}-name"), spec.label.to_string()).text_color(muted_color),
            )
        }
    };
    // A button row: `(value, text)` pairs, the chosen one marked.
    let buttons = |options: Vec<(String, String)>, chosen: &str, on_pick: Pick| {
        group(&fid, spec.label)
            .flex()
            .flex_wrap()
            .gap_1()
            .children(options.into_iter().map(|(value, text)| {
                let suffix = if value.is_empty() {
                    "none"
                } else {
                    value.as_str()
                };
                let pick = on_pick.clone();
                let main = main.clone();
                let v = value.clone();
                button(
                    format!("{fid}-{suffix}"),
                    &text,
                    chosen == value,
                    !read_only,
                    cx,
                )
                .on_click(move |_, window, cx| {
                    let (pick, v) = (pick.clone(), v.clone());
                    main.update(cx, |m, cx| pick(m, window, cx, &v)).ok();
                })
            }))
            .into_any_element()
    };
    let key = spec.key;
    if spec.control == Control::Note {
        return wrap
            .child(label(
                &format!("wf-inspector-field-{}-hint", spec.id),
                note_plain(&m::note_text(spec, workflow, cfg)),
            ))
            .text_color(muted_color)
            .text_size(TEXT_HINT)
            .into_any_element();
    }
    let control: AnyElement = match spec.control {
        c if m::row_kind(c).is_some() => row_editor(main, spec, edits, read_only, cx),
        c if m::is_text(c) => match rows.iter().find(|r| r.generic.is_none() && r.id == spec.id) {
            Some(FieldRow {
                ctl: Ctl::Line(i), ..
            }) => line_input(&fid, spec.label, i).into_any_element(),
            Some(FieldRow {
                ctl: Ctl::Area(a), ..
            }) => textarea(&fid, spec.label, a).into_any_element(),
            None => div().into_any_element(),
        },
        Control::Toggle { .. } => {
            let on = m::flag_value(spec, cfg);
            switch(&fid, spec.label, on, cx)
                .on_click(act(main, move |m, window, cx| {
                    m.edit_cfg(window, cx, |c| m::apply_flag(c, key, !on))
                }))
                .into_any_element()
        }
        Control::Choice(list) => {
            let cur = m::choice_value(spec, cfg);
            let mut options: Vec<(String, String)> = list
                .iter()
                .map(|o| {
                    (
                        o.to_string(),
                        if o.is_empty() {
                            "—".into()
                        } else {
                            o.to_string()
                        },
                    )
                })
                .collect();
            if !cur.is_empty() && !list.contains(&cur.as_str()) {
                options.push((cur.clone(), cur.clone()));
            }
            buttons(
                options,
                &cur,
                Rc::new(move |m, window, cx, v| {
                    m.edit_cfg(window, cx, |c| m::apply_choice(c, key, v))
                }),
            )
        }
        Control::Derived(d) => {
            let cur = m::derived_read(d, cfg);
            let options = m::derived_options(d)
                .into_iter()
                .map(|o| (o.to_string(), m::derived_label(d, o)))
                .collect();
            buttons(
                options,
                &cur,
                Rc::new(move |m, window, cx, v| {
                    m.edit_cfg(window, cx, |c| m::derived_write(d, c, v))
                }),
            )
        }
        Control::Picker(source) => {
            let cur = m::choice_value(spec, cfg);
            let list = m::picker_options(source, refs, types);
            let mut options: Vec<(String, String)> =
                list.iter().map(|o| (o.clone(), o.clone())).collect();
            if !cur.is_empty() && cur != "unset" && !list.contains(&cur) {
                options.push((cur.clone(), format!("{cur} (missing)")));
            }
            if options.is_empty() {
                muted("none available", cx).into_any_element()
            } else {
                let script = source == Source::Script;
                buttons(
                    options,
                    &cur,
                    Rc::new(move |m, window, cx, v| {
                        if script {
                            m.pick_script(v, window, cx)
                        } else {
                            m.edit_cfg(window, cx, |c| m::apply_choice(c, key, v))
                        }
                    }),
                )
            }
        }
        Control::Checks(vocab) => {
            let ticked = m::checked(cfg, key);
            group(&fid, spec.label)
                .flex()
                .flex_col()
                .gap_1()
                .children(vocab.iter().map(|&opt| {
                    let on = ticked.iter().any(|t| t == opt);
                    switch(&format!("{fid}-{opt}"), opt, on, cx).on_click(act(
                        main,
                        move |m, window, cx| {
                            m.edit_cfg(window, cx, |c| m::toggle_check(c, key, opt))
                        },
                    ))
                }))
                .into_any_element()
        }
        _ => div().into_any_element(),
    };
    let hint_text = spec.hint.replace('`', "");
    let toggle = matches!(spec.control, Control::Toggle { .. });
    let mut out = if toggle { wrap } else { name(wrap) }.child(control);
    if !hint_text.is_empty() {
        out = out.child(hint(hint_text));
    }
    out.into_any_element()
}

/// The cells of a row editor, as typed.
fn edit_texts(edit: &RowEdit, cx: &App) -> Vec<Vec<String>> {
    edit.rows
        .iter()
        .map(|r| r.iter().map(|i| i.read(cx).value().to_string()).collect())
        .collect()
}

/// `.wf-output-card`: a cli or script node's stdout and stderr for the shown
/// run, bottom right of the stage. The log follows its tail unless the person
/// scrolled up.
fn output_panel(
    main: &WeakEntity<Main>,
    title: &str,
    out: Option<m::StepOutput>,
    c: &Canvas,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let p = crate::theme::palette(cx).clone();
    let status = out
        .as_ref()
        .and_then(|o| status_word(Some(o.status), false))
        .unwrap_or_else(|| "not run yet".to_string());
    let text = match out.as_ref().map(|o| o.text.as_str()) {
        Some(t) if !t.is_empty() => t.to_string(),
        _ => m::output_empty_text(out.as_ref()).to_string(),
    };
    let (handle, follow) = (c.output_scroll.clone(), c.output_follow.clone());
    if follow.get() {
        handle.scroll_to_bottom();
    }
    let close = main.clone();
    let lines = text
        .lines()
        .map(|l| div().child(if l.is_empty() { " " } else { l }.to_string()))
        .collect::<Vec<_>>();
    group("wf-output", &format!("Output of {title}"))
        .absolute()
        .right(px(16.))
        .bottom(px(42.))
        .w(px(576.))
        .max_w_full()
        .h(px(320.))
        .flex()
        .flex_col()
        .rounded(crate::theme::tokens::RADIUS_MD)
        .border_1()
        .border_color(theme.border)
        .bg(p.panel)
        .text_size(px(12.8))
        .on_mouse_down(MouseButton::Left, |_: &MouseDownEvent, _, cx| {
            cx.stop_propagation()
        })
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(9.6))
                .px(px(12.))
                .py(px(8.))
                .border_b_1()
                .border_color(theme.border)
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .font_weight(crate::theme::tokens::WEIGHT_HEADING)
                        .child(title.to_string()),
                )
                .child(label("wf-output-status", status).text_color(p.muted))
                .child(
                    crate::theme::button(
                        tagged("wf-output-close".to_string(), "Close output"),
                        false,
                        true,
                        cx,
                    )
                    .flex_none()
                    .child("\u{d7}")
                    .on_click(move |_, _, cx| {
                        close.update(cx, |m, cx| m.close_output(cx)).ok();
                    }),
                ),
        )
        .child(
            group("wf-output-log", &text)
                .flex_1()
                .min_h(px(0.))
                .overflow_y_scroll()
                .track_scroll(&handle)
                .px(px(12.))
                .py(px(9.6))
                .flex()
                .flex_col()
                .font_family(crate::theme::tokens::FONT_MONO)
                .text_size(px(12.))
                .on_scroll({
                    let handle = handle.clone();
                    move |_: &ScrollEvent, window, cx| {
                        cx.stop_propagation();
                        let (handle, follow) = (handle.clone(), follow.clone());
                        window.on_next_frame(move |_, _| {
                            follow.set(m::follows_tail(
                                f32::from(handle.max_offset().y),
                                -f32::from(handle.offset().y),
                                0.,
                            ));
                        });
                    }
                })
                .children(lines),
        )
        .into_any_element()
}

/// A field edited as rows: an entry box per cell, a `×` on each row and a
/// `+` below (both hidden on a built-in).
fn row_editor(
    main: &WeakEntity<Main>,
    spec: &'static m::FieldSpec,
    edits: &[RowEdit],
    read_only: bool,
    cx: &App,
) -> AnyElement {
    let Some(edit) = edits.iter().find(|e| e.id == spec.id) else {
        return div().into_any_element();
    };
    let fid = format!("wf-inspector-field-{}", spec.id);
    let kind = edit.kind;
    let rows = edit.rows.iter().enumerate().map(|(i, boxes)| {
        let cells = boxes.iter().enumerate().map(|(c, input)| {
            let (id, aria) = match (kind, c) {
                (m::RowKind::Values, 0) => (format!("{fid}-{i}-name"), "name".to_string()),
                (m::RowKind::Values, _) => (format!("{fid}-{i}-value"), "value".to_string()),
                (m::RowKind::Options, _) => (format!("{fid}-{i}"), format!("Option {}", i + 1)),
                (m::RowKind::Cases, 0) => {
                    (format!("{fid}-{i}-match"), format!("Case {} match", i + 1))
                }
                (m::RowKind::Cases, _) => {
                    (format!("{fid}-{i}-label"), format!("Case {} label", i + 1))
                }
            };
            div()
                .flex_1()
                .min_w(px(0.))
                .child(line_input(&id, &aria, input))
        });
        let remove = (!read_only).then(|| {
            let aria = if kind == m::RowKind::Cases {
                format!("Remove case {}", i + 1)
            } else {
                "remove".to_string()
            };
            let field = spec.id.to_string();
            crate::theme::button(
                crate::panels::tip(tagged(format!("{fid}-{i}-remove"), aria), "remove"),
                false,
                true,
                cx,
            )
            .flex_none()
            .child("\u{d7}")
            .on_click(act(main, move |m, _, cx| m.remove_row(&field, i, cx)))
        });
        div()
            .flex()
            .items_center()
            .gap_1()
            .children(cells)
            .children(remove)
    });
    let add = (!read_only).then(|| {
        let field = spec.id.to_string();
        let text = match kind {
            m::RowKind::Values => "+ value",
            m::RowKind::Options => "+ option",
            m::RowKind::Cases => "+ case",
        };
        button(format!("{fid}-add"), text, false, true, cx)
            .on_click(act(main, move |m, window, cx| {
                m.add_row(&field, m::blank_row(kind), window, cx)
            }))
    });
    // A switch's catch-all edge is not editable.
    let default = (kind == m::RowKind::Cases).then(|| {
        label(&format!("{fid}-default"), "default".to_string())
            .text_color(cx.theme().muted_foreground)
    });
    group(&fid, spec.label)
        .flex()
        .flex_col()
        .gap_1()
        .children(rows)
        .children(add)
        .children(default)
        .into_any_element()
}

/// A note's text without its code-span backticks.
fn note_plain(text: &str) -> String {
    text.replace('`', "")
}

impl Main {
    /// Applies `edit` to the inspector's working config (a choice, switch,
    /// picker or check box was clicked) and refills the text boxes whose key
    /// it changed. A built-in is read-only.
    fn edit_cfg(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        edit: impl FnOnce(&Value) -> Value,
    ) {
        if self.canvas_read_only() {
            return;
        }
        let Some(ins) = self.canvas_mut().and_then(|c| c.inspector.as_mut()) else {
            return;
        };
        let new = edit(&ins.cfg);
        if new == ins.cfg {
            return;
        }
        let old = std::mem::replace(&mut ins.cfg, new.clone());
        let mut refill: Vec<(Ctl, String)> = Vec::new();
        for spec in m::inspector_fields(ins.kind) {
            if m::is_text(spec.control)
                && m::config_at(&old, spec.key) != m::config_at(&new, spec.key)
                && let Some(row) = ins
                    .rows
                    .iter()
                    .find(|r| r.generic.is_none() && r.id == spec.id)
            {
                refill.push((row.ctl.clone(), m::spec_text(spec, &new)));
            }
        }
        for (ctl, text) in refill {
            match ctl {
                Ctl::Line(i) => i.update(cx, |s, cx| s.set_value(text, window, cx)),
                Ctl::Area(a) => a.update(cx, |s, cx| s.set_value(text, window, cx)),
            }
        }
        cx.notify();
    }

    /// Picks a script, and adds a values row for each of its declared
    /// arguments that has none yet (as the web does).
    fn pick_script(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.edit_cfg(window, cx, |c| m::apply_choice(c, "script", name));
        if self.canvas_read_only() {
            return;
        }
        let Some(c) = self.canvas_mut() else {
            return;
        };
        let args: Vec<String> = c
            .refs
            .scripts
            .iter()
            .find(|s| s.name == name)
            .map(|s| s.args.clone())
            .unwrap_or_default();
        let Some(edit) = c
            .inspector
            .as_ref()
            .and_then(|i| i.edits.iter().find(|e| e.kind == m::RowKind::Values))
        else {
            return;
        };
        let (field, have) = (edit.id.clone(), edit_texts(edit, cx));
        for arg in m::missing_value_names(&args, &have) {
            self.add_row(&field, vec![arg, String::new()], window, cx);
        }
    }

    /// A row editor's `+`: a new row with `cells` (blank unless a script's
    /// argument names it).
    fn add_row(
        &mut self,
        field: &str,
        cells: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.canvas_read_only() {
            return;
        }
        let boxes: Vec<Entity<InputState>> = cells
            .into_iter()
            .map(|t| cx.new(|cx| InputState::new(window, cx).default_value(t)))
            .collect();
        let subs: Vec<Subscription> = boxes
            .iter()
            .map(|i| cx.subscribe(i, |_, _, _: &InputEvent, cx| cx.notify()))
            .collect();
        let Some(ins) = self.canvas_mut().and_then(|c| c.inspector.as_mut()) else {
            return;
        };
        let Some(edit) = ins.edits.iter_mut().find(|e| e.id == field) else {
            return;
        };
        edit.rows.push(boxes);
        ins._subs.extend(subs);
        cx.notify();
    }

    /// A row editor's `×`: the row at `at` goes.
    fn remove_row(&mut self, field: &str, at: usize, cx: &mut Context<Self>) {
        if self.canvas_read_only() {
            return;
        }
        let Some(edit) = self
            .canvas_mut()
            .and_then(|c| c.inspector.as_mut())
            .and_then(|i| i.edits.iter_mut().find(|e| e.id == field))
        else {
            return;
        };
        if at < edit.rows.len() {
            edit.rows.remove(at);
        }
        cx.notify();
    }

    /// The editor's expand / collapse button (and a click on the dialog's
    /// backdrop): the draft stays as it is.
    fn set_expanded(&mut self, on: bool, cx: &mut Context<Self>) {
        if let Some(c) = self.canvas_mut() {
            c.expanded = on && c.inspector.is_some();
        }
        cx.notify();
    }

    /// A node card's output button: opens that node's output panel, or closes
    /// it when it is the one open.
    fn toggle_output(&mut self, node: i64, cx: &mut Context<Self>) {
        if let Some(c) = self.canvas_mut() {
            c.output = if c.output == Some(node) {
                None
            } else {
                Some(node)
            };
            c.output_follow.set(true);
        }
        cx.notify();
    }

    fn close_output(&mut self, cx: &mut Context<Self>) {
        if let Some(c) = self.canvas_mut() {
            c.output = None;
        }
        cx.notify();
    }

    /// Reads what the pickers offer: the scripts, the library's agents and
    /// the other workflows.
    fn load_refs(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(wid) = self.workflows.builder.as_ref().map(|b| b.id()) else {
            return;
        };
        self.db_call(
            window,
            cx,
            move |store| {
                let scripts = store
                    .list_scripts(None)?
                    .into_iter()
                    .map(|s| m::RefScript {
                        name: s.name,
                        args: s.args.into_iter().map(|a| a.name).collect(),
                    })
                    .collect();
                let agents = naru::core::library::effective_items(store, None)?
                    .into_iter()
                    .filter(|i| i.kind == naru::core::LibraryKind::Agent)
                    .map(|i| i.name)
                    .collect();
                let workflows = store
                    .list_workflows(None)?
                    .into_iter()
                    .filter(|w| w.id != wid)
                    .map(|w| w.name)
                    .collect();
                Ok(m::Refs {
                    scripts,
                    agents,
                    workflows,
                })
            },
            move |this, got, _, cx| {
                // The builder may have moved on to another workflow.
                if this.workflows.builder.as_ref().map(|b| b.id()) != Some(wid) {
                    return;
                }
                if let Some(c) = this.canvas_mut() {
                    match got {
                        Ok(refs) => {
                            c.refs = refs;
                            c.refs_error = None;
                        }
                        Err(e) => {
                            c.refs_error = Some(format!("could not read the pickers' lists: {e}"))
                        }
                    }
                    cx.notify();
                }
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zooming_keeps_the_point_under_the_cursor() {
        let (pan, zoom) = zoom_about((10., 20.), 1., 2., (110., 120.));
        assert_eq!(zoom, 2.);
        // The canvas point (100, 100) was at (110, 120) and still is.
        assert_eq!((pan.0 + 100. * zoom, pan.1 + 100. * zoom), (110., 120.));
        let (_, z) = zoom_about((0., 0.), 1.9, 2., (0., 0.));
        assert_eq!(z, MAX_ZOOM);
        let (_, z) = zoom_about((0., 0.), 0.4, 0.1, (0., 0.));
        assert_eq!(z, MIN_ZOOM);
    }

    #[test]
    fn a_fit_centres_the_graph_and_never_zooms_in_past_one() {
        let (pan, z) = fit_view((100., 100., 200., 100.), (800., 600.));
        assert_eq!(z, 1.);
        assert_eq!(pan, (200., 150.));
        let (_, z) = fit_view((0., 0., 2000., 100.), (800., 600.));
        assert!((MIN_ZOOM..0.4).contains(&z));
    }

    #[test]
    fn a_new_node_lands_in_from_the_corner_and_staggers() {
        assert_eq!(free_spot(0, (0., 0.), 1.), (80., 80.));
        assert_eq!(free_spot(2, (0., 0.), 1.), (160., 160.));
        assert_eq!(free_spot(5, (0., 0.), 1.), (80., 80.));
        assert_eq!(free_spot(0, (-100., 0.), 2.), (90., 40.));
    }

    #[test]
    fn a_curve_runs_from_one_end_to_the_other() {
        let pts = bezier((10., 10.), (210., 110.), 1.);
        assert_eq!(pts.first(), Some(&(10., 10.)));
        let last = pts.last().unwrap();
        assert!((last.0 - 210.).abs() < 0.01 && (last.1 - 110.).abs() < 0.01);
    }

    #[test]
    fn a_status_word_names_a_handled_failure() {
        assert_eq!(status_word(None, false), None);
        assert_eq!(
            status_word(Some(WorkflowStepStatus::Ok), false).as_deref(),
            Some("ok")
        );
        assert_eq!(
            status_word(Some(WorkflowStepStatus::Failed), true).as_deref(),
            Some("failed · handled")
        );
        assert_eq!(
            status_word(Some(WorkflowStepStatus::Failed), false).as_deref(),
            Some("failed")
        );
    }

    #[test]
    fn a_saved_view_comes_back_per_workflow() {
        let mut layout = Layout::default();
        layout.panels.insert(
            VIEW_KEY.into(),
            json!({"7": {"tx": 12.0, "ty": -4.0, "scale": 1.5}}),
        );
        let c = Canvas::restored(&layout, 7);
        assert_eq!((c.pan(), c.zoom()), ((12., -4.), 1.5));
        let other = Canvas::restored(&layout, 8);
        assert_eq!((other.pan(), other.zoom()), ((0., 0.), 1.));
    }
}
