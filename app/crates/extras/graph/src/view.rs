//! Obsidian-like graph: dots sized by their links, springs between linked files, pan (drag the
//! background), zoom (wheel), drag a dot, hover lights a dot and its neighbours, a click selects
//! it (local: walks to it), a double click opens it; a search box lights the dots it matches.
//! `Local` follows the active file in the left column; `Global` is the whole project.

use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant},
};

use fcard_core::{Document, GraphPalette, Location, Workspace, graph_palette};
use fcard_logic::{
    force::Sim,
    fuzzy,
    graph::{self, GraphData, NodeKind, local},
};
use gpui_kit::{
    AnyElement, App, Bounds, Context, Entity, FocusHandle, Global, Hsla, InteractiveElement as _,
    IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _,
    PathBuilder, Pixels, Point, Render, ScrollEvent, SharedString, Styled as _, Subscription,
    TransformationMatrix, Window,
    base::input::DiagnosticSeverity,
    canvas,
    component::{
        ActiveTheme as _, Icon, Sizable as _,
        button::{Button, ButtonVariants as _},
        h_flex,
        input::{Input, InputEvent, InputState},
        v_flex,
    },
    div, fill, point,
    prelude::*,
    px, size,
};

use crate::{
    ToggleGlobal,
    model::{Model, active_path},
};

/// The left-column (local) graph, for the toggle and tests.
pub struct Handle(pub Entity<GraphView>);
impl Global for Handle {}

/// The center-tab (global) graph.
pub struct GlobalHandle(pub Entity<GraphView>);
impl Global for GlobalHandle {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Local,
    Global,
}

/// Below this many dots every label shows; above, only hovered, neighbours and the center.
const ALL_LABELS: usize = 40;
const LABEL_W: f32 = 140.;

/// World to screen: `center` is the stage middle in window pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Cam {
    pan: (f32, f32),
    zoom: f32,
}

impl Cam {
    fn to_screen(self, center: (f32, f32), p: (f32, f32)) -> (f32, f32) {
        (
            center.0 + (p.0 - self.pan.0) * self.zoom,
            center.1 + (p.1 - self.pan.1) * self.zoom,
        )
    }

    fn to_world(self, center: (f32, f32), s: (f32, f32)) -> (f32, f32) {
        (
            self.pan.0 + (s.0 - center.0) / self.zoom,
            self.pan.1 + (s.1 - center.1) / self.zoom,
        )
    }

    /// Zoom by `factor` keeping the world point under `at` (screen) still.
    fn zoom_at(self, center: (f32, f32), at: (f32, f32), factor: f32) -> Self {
        let world = self.to_world(center, at);
        let zoom = (self.zoom * factor).clamp(0.05, 8.);
        Self {
            pan: (
                world.0 - (at.0 - center.0) / zoom,
                world.1 - (at.1 - center.1) / zoom,
            ),
            zoom,
        }
    }

    /// Frame every point in a stage of `size` pixels.
    fn fit(points: &[(f32, f32)], size: (f32, f32)) -> Self {
        let (mut lo, mut hi) = ((f32::MAX, f32::MAX), (f32::MIN, f32::MIN));
        for &(x, y) in points {
            lo = (lo.0.min(x), lo.1.min(y));
            hi = (hi.0.max(x), hi.1.max(y));
        }
        if points.is_empty() {
            return Self::default();
        }
        let (w, h) = (hi.0 - lo.0 + 80., hi.1 - lo.1 + 80.);
        Self {
            pan: (f32::midpoint(lo.0, hi.0), f32::midpoint(lo.1, hi.1)),
            zoom: (size.0 / w).min(size.1 / h).clamp(0.05, 1.5),
        }
    }
}

impl Default for Cam {
    fn default() -> Self {
        Self {
            pan: (0., 0.),
            zoom: 1.,
        }
    }
}

/// Radius in world units: bigger with more links.
#[expect(clippy::cast_precision_loss, reason = "degrees are small")]
fn radius(degree: usize) -> f32 {
    4. + (degree as f32).sqrt() * 2.
}

/// The dot under screen point `s` (nearest within its radius, at least 6px).
fn hit(
    cam: Cam,
    center: (f32, f32),
    pos: &[(f32, f32)],
    radii: &[f32],
    s: (f32, f32),
) -> Option<usize> {
    pos.iter()
        .zip(radii)
        .enumerate()
        .filter_map(|(i, (&p, &r))| {
            let (x, y) = cam.to_screen(center, p);
            let d = ((x - s.0).powi(2) + (y - s.1).powi(2)).sqrt();
            (d <= (r * cam.zoom).max(6.)).then_some((i, d))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i)
}

enum Drag {
    Node { ix: usize, moved: bool },
    Pan { last: (f32, f32) },
}

pub struct GraphView {
    mode: Mode,
    model: Entity<Model>,
    pub(crate) focus: FocusHandle,
    /// What is drawn (local: the active file first).
    pub(crate) shown: GraphData,
    /// Local: the file the neighbourhood is around.
    center: Option<PathBuf>,
    /// Local: the symbol under the cursor there; the innermost one with a node is the center.
    symbol: Vec<String>,
    /// Local: the node clicked in the graph (its path), the center until the editor moves again;
    /// walking the graph neither opens tabs nor follows them.
    pinned: Option<String>,
    sim: Sim,
    cam: Cam,
    /// Set once the user pans or zooms: stop auto-framing.
    manual: bool,
    hover: Option<usize>,
    /// The clicked dot (its path), lit like a hover until another click.
    selected: Option<String>,
    /// Motion: when the hover moved (the dot left behind shrinks back), when a dot was picked.
    hover_at: Option<Instant>,
    prev_hover: Option<usize>,
    picked_at: Option<Instant>,
    drag: Option<Drag>,
    bounds: Rc<Cell<Bounds<Pixels>>>,
    /// The search box, made at the first render (an input needs the window).
    search: Option<Entity<InputState>>,
    /// Dots whose label matches the search, best first.
    pub(crate) matches: Vec<usize>,
    legend: bool,
    /// Kinds switched off in the legend.
    pub(crate) hidden: Vec<NodeKind>,
    /// File extensions of the languages switched off.
    pub(crate) hidden_langs: Vec<&'static str>,
    /// Node paths of the files whose open document has errors.
    errors: HashSet<String>,
    /// One observer per open document: diagnostics arrive on its editor.
    diag: HashMap<PathBuf, Subscription>,
    subs: Vec<Subscription>,
}

fn xy(p: Point<Pixels>) -> (f32, f32) {
    (f32::from(p.x), f32::from(p.y))
}

impl GraphView {
    pub fn new(mode: Mode, model: Entity<Model>, cx: &mut Context<Self>) -> Self {
        let ws = Workspace::global(cx);
        let subs = vec![
            cx.observe(&model, |v, _, cx| {
                v.refresh(cx);
                v.count_errors(cx);
            }),
            cx.observe(&ws, |v, _, cx| {
                if v.mode == Mode::Local {
                    v.follow(cx);
                }
                v.watch_errors(cx);
            }),
        ];
        // No refresh here: the workspace is mid-update while extras build views, and the model
        // is empty until its first scan notifies.
        Self {
            mode,
            model,
            focus: cx.focus_handle(),
            shown: GraphData::default(),
            center: None,
            symbol: Vec::new(),
            pinned: None,
            sim: Sim::new(0, &[]),
            cam: Cam::default(),
            manual: false,
            hover: None,
            selected: None,
            hover_at: None,
            prev_hover: None,
            picked_at: None,
            drag: None,
            bounds: Rc::default(),
            search: None,
            matches: Vec::new(),
            legend: false,
            hidden: Vec::new(),
            hidden_langs: Vec::new(),
            errors: HashSet::new(),
            diag: HashMap::new(),
            subs,
        }
    }

    /// Local: re-center on the symbol under the cursor (same events as the right panel).
    pub(crate) fn locate(&mut self, loc: &Location, cx: &mut Context<Self>) {
        self.symbol = loc.symbol.clone().unwrap_or_default();
        self.pinned = None;
        self.refresh(cx);
    }

    /// Local: re-center when the active file changed.
    fn follow(&mut self, cx: &mut Context<Self>) {
        if active_path(cx) != self.center {
            self.pinned = None;
            self.refresh(cx);
        }
    }

    /// Recompute what is shown from the model (and the active file); restart the layout on change.
    pub(crate) fn refresh(&mut self, cx: &mut Context<Self>) {
        let model = self.model.read(cx);
        let shown = match self.mode {
            Mode::Global => (*model.data).clone(),
            Mode::Local => {
                self.center = active_path(cx);
                // A clicked node, else the cursor's symbol, else (no file) the project root.
                let at = |p: &str| model.data.nodes.iter().position(|n| n.path == p);
                if self.pinned.as_deref().is_some_and(|n| at(n).is_none()) {
                    self.pinned = None; // deleted or renamed: back to following the editor
                }
                // Walking the graph shows one hop only, like a tree level; following the editor
                // uses the configured depth.
                let (ix, depth) = match (&self.pinned, &self.center) {
                    (Some(n), _) => (at(n), 1),
                    (None, Some(p)) => (model.index_of(p, &self.symbol), model.settings.depth),
                    (None, None) => (at(""), 1),
                };
                ix.map_or_else(GraphData::default, |ix| local(&model.data, ix, depth))
            }
        };
        // The local center always stays, or there would be nothing to walk from.
        let local = self.mode == Mode::Local;
        let shown = graph::retain(&shown, |i, n| {
            let off_lang = extension(&n.path).is_some_and(|e| self.hidden_langs.contains(&e));
            (local && i == 0) || !(self.hidden.contains(&n.kind) || off_lang)
        });
        if shown != self.shown {
            let mut sim = Sim::new(shown.nodes.len(), &shown.edges);
            // Nodes still shown keep their place, so moving the center does not reshuffle.
            let old: HashMap<&str, (f32, f32)> = self
                .shown
                .nodes
                .iter()
                .map(|n| n.path.as_str())
                .zip(self.sim.positions().iter().copied())
                .collect();
            for (i, p) in shown
                .nodes
                .iter()
                .enumerate()
                .filter_map(|(i, n)| old.get(n.path.as_str()).map(|p| (i, *p)))
            {
                sim.pin(i, Some(p));
                sim.pin(i, None);
            }
            // Reframe for a new center (or the first data), not when a save changes the links.
            let reframe = match self.mode {
                Mode::Local => {
                    self.shown.nodes.first().map(|n| &n.path)
                        != shown.nodes.first().map(|n| &n.path)
                }
                Mode::Global => self.shown.nodes.is_empty(),
            };
            self.sim = sim;
            self.shown = shown;
            (self.hover, self.prev_hover, self.drag) = (None, None, None);
            if reframe {
                self.manual = false;
            }
            self.find(false, cx);
        }
    }

    /// Observe the editors of the open documents, then recount the files with errors.
    fn watch_errors(&mut self, cx: &mut Context<Self>) {
        let ws = Workspace::global(cx);
        let editors: Vec<_> = ws
            .read(cx)
            .documents()
            .iter()
            .map(|d| (d.path.clone(), d.editor().clone()))
            .collect();
        self.diag.retain(|p, _| editors.iter().any(|(q, _)| q == p));
        for (path, editor) in editors {
            if let std::collections::hash_map::Entry::Vacant(e) = self.diag.entry(path) {
                e.insert(cx.observe(&editor, |v, _, cx| v.count_errors(cx)));
            }
        }
        self.count_errors(cx);
    }

    /// shortcut: errors come from open documents only (the editor holds them); a project-wide
    /// problems list in the core would cover closed files.
    fn count_errors(&mut self, cx: &mut Context<Self>) {
        let ws = Workspace::global(cx);
        let errors: HashSet<String> = {
            let model = self.model.read(cx);
            ws.read(cx)
                .documents()
                .iter()
                .filter(|d| has_errors(d, cx))
                .filter_map(|d| model.relative(&d.path))
                .collect()
        };
        if errors != self.errors {
            self.errors = errors;
            cx.notify();
        }
    }

    /// Rank the dots against the search box; `jump` brings the best match to the middle.
    pub(crate) fn find(&mut self, jump: bool, cx: &mut Context<Self>) {
        let q = self
            .search
            .as_ref()
            .map_or_default(|s| s.read(cx).value().trim().to_owned());
        self.matches = if q.is_empty() {
            Vec::new()
        } else {
            let labels = self.shown.nodes.iter().map(|n| n.label.as_str());
            fuzzy::rank(&q, labels, usize::MAX)
                .into_iter()
                .map(|(ix, _)| ix)
                .collect()
        };
        let best = self
            .matches
            .first()
            .and_then(|&ix| self.sim.positions().get(ix));
        if let Some(&p) = best.filter(|_| jump) {
            self.cam.pan = p;
            self.manual = true;
        }
        cx.notify();
    }

    /// The search box, made on first use.
    pub(crate) fn search_box(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        if let Some(s) = &self.search {
            return s.clone();
        }
        let s = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Search nodes")
                .clean_on_escape()
        });
        let sub = cx.subscribe_in(&s, window, |v, _, ev: &InputEvent, window, cx| match ev {
            InputEvent::Change => v.find(true, cx),
            InputEvent::PressEnter { .. } => {
                if let Some(&ix) = v.matches.first() {
                    v.open(ix, window, cx);
                }
            }
            InputEvent::Focus | InputEvent::Blur => {}
        });
        self.subs.push(sub);
        self.search = Some(s.clone());
        s
    }

    /// Frame every dot again (and keep framing while the layout moves).
    fn fit(&mut self, cx: &mut Context<Self>) {
        let b = self.bounds.get();
        let stage = (f32::from(b.size.width), f32::from(b.size.height));
        self.cam = Cam::fit(self.sim.positions(), stage);
        self.manual = false;
        cx.notify();
    }

    fn stage_center(&self) -> (f32, f32) {
        xy(self.bounds.get().center())
    }

    fn radii(&self) -> Vec<f32> {
        self.shown.nodes.iter().map(|n| radius(n.degree)).collect()
    }

    fn hit(&self, s: (f32, f32)) -> Option<usize> {
        let radii = self.radii();
        hit(
            self.cam,
            self.stage_center(),
            self.sim.positions(),
            &radii,
            s,
        )
    }

    fn mouse_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        let s = xy(ev.position);
        self.drag = Some(match self.hit(s) {
            Some(ix) => Drag::Node { ix, moved: false },
            None => Drag::Pan { last: s },
        });
    }

    fn mouse_move(&mut self, ev: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        let s = xy(ev.position);
        let center = self.stage_center();
        match &mut self.drag {
            Some(Drag::Node { ix, moved }) => {
                *moved = true;
                let at = self.cam.to_world(center, s);
                self.sim.pin(*ix, Some(at));
                self.sim.reheat();
            }
            Some(Drag::Pan { last }) => {
                let (dx, dy) = (s.0 - last.0, s.1 - last.1);
                *last = s;
                self.cam.pan.0 -= dx / self.cam.zoom;
                self.cam.pan.1 -= dy / self.cam.zoom;
                self.manual = true;
            }
            None => {
                let hover = self.hit(s);
                if hover == self.hover {
                    return;
                }
                (self.prev_hover, self.hover) = (self.hover, hover);
                self.hover_at = Some(Instant::now());
            }
        }
        cx.notify();
    }

    fn mouse_up(&mut self, ev: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        match self.drag.take() {
            Some(Drag::Node { ix, moved: false }) => self.click(ix, ev.click_count, window, cx),
            Some(Drag::Node { ix, moved: true }) => self.sim.pin(ix, None),
            _ => {}
        }
        cx.notify();
    }

    fn scroll(&mut self, ev: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let dy = f32::from(ev.delta.pixel_delta(px(16.)).y);
        let center = self.stage_center();
        self.cam = self
            .cam
            .zoom_at(center, xy(ev.position), (dy * 0.002).exp());
        self.manual = true;
        cx.notify();
    }

    /// `count` clicks on dot `ix`: one selects it (local: it becomes the center, walking the
    /// graph without opening tabs), two open it. A walked-to dot keeps its place, so the second
    /// click of a double click lands on it again.
    pub(crate) fn click(
        &mut self,
        ix: usize,
        count: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if count >= 2 {
            return self.open(ix, window, cx);
        }
        let Some(path) = self.shown.nodes.get(ix).map(|n| n.path.clone()) else {
            return;
        };
        if self.mode == Mode::Local && ix != 0 {
            self.pinned = Some(path);
            self.picked_at = Some(Instant::now());
            self.refresh(cx);
        } else {
            self.selected = Some(path);
            self.picked_at = Some(Instant::now());
            cx.notify();
        }
    }

    /// Open dot `ix` in the editor (a member in function focus). Folders never open.
    fn open(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some((path, kind)) = self.shown.nodes.get(ix).map(|n| (n.path.clone(), n.kind)) else {
            return;
        };
        if kind == NodeKind::Folder {
            return;
        }
        // `file#Type/member` nodes open their symbol; file nodes just the file.
        let (file, symbol) = path.split_once('#').unwrap_or((&path, ""));
        let Some(path) = self.model.read(cx).absolute(file) else {
            return;
        };
        let symbol: Vec<String> = symbol
            .split('/')
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect();
        Workspace::global(cx).update(cx, |ws, cx| {
            if symbol.is_empty() {
                ws.open_path(path, window, cx);
            } else {
                ws.open_symbol(path, symbol, window, cx);
            }
        });
    }

    /// The hovered dot, else the selected one.
    fn focal(&self) -> Option<usize> {
        self.hover.or_else(|| {
            let p = self.selected.as_deref()?;
            self.shown.nodes.iter().position(|n| n.path == p)
        })
    }

    /// The focal dot and its neighbours, and the search matches (empty: nothing is dimmed).
    fn lit(&self) -> HashSet<usize> {
        let mut lit: HashSet<usize> = self.matches.iter().copied().collect();
        if let Some(h) = self.focal() {
            let near = self
                .shown
                .edges
                .iter()
                .filter_map(|&(a, b)| match (a == h, b == h) {
                    (true, _) => Some(b),
                    (_, true) => Some(a),
                    _ => None,
                });
            lit.extend(near.chain([h]));
        }
        lit
    }

    /// Per dot: its file has errors (the file's dot and its types, not the members).
    fn bad(&self) -> Vec<bool> {
        self.shown
            .nodes
            .iter()
            .map(|n| {
                let (file, sym) = n.path.split_once('#').unwrap_or((&n.path, ""));
                !sym.contains('/') && self.errors.contains(file)
            })
            .collect()
    }
}

/// The open document has error diagnostics.
fn has_errors(doc: &Document, cx: &App) -> bool {
    let editor = doc.editor().read(cx);
    editor.diagnostics().is_some_and(|set| {
        set.range(0..usize::MAX)
            .any(|d| d.severity == DiagnosticSeverity::Error)
    })
}

fn kind_color(kind: NodeKind, pal: &GraphPalette) -> Hsla {
    match kind {
        NodeKind::Class => pal.class,
        NodeKind::Interface => pal.interface,
        NodeKind::Enum | NodeKind::Record => pal.enum_,
        NodeKind::Markdown | NodeKind::Text => pal.note,
        NodeKind::Field | NodeKind::Method => pal.member,
        NodeKind::Folder | NodeKind::Other => pal.dir,
    }
}

fn kind_icon(kind: NodeKind) -> &'static str {
    match kind {
        NodeKind::Class => "icons/box.svg",
        NodeKind::Interface => "icons/plug.svg",
        NodeKind::Enum | NodeKind::Record => "icons/list.svg",
        NodeKind::Markdown | NodeKind::Text => "icons/file-text.svg",
        NodeKind::Field => "icons/variable.svg",
        NodeKind::Method => "icons/square-function.svg",
        NodeKind::Folder => "icons/folder.svg",
        NodeKind::Other => "icons/file.svg",
    }
}

/// Everything the canvas paints, captured at render.
struct Scene {
    pos: Vec<(f32, f32)>,
    radii: Vec<f32>,
    colors: Vec<Hsla>,
    icons: Vec<&'static str>,
    edges: Vec<(usize, usize)>,
    /// Per edge: a "holds" edge (folder/file/type/member), drawn faint; uses and links stand out.
    tree: Vec<bool>,
    /// `(from, to)` of the uses and links: the focal dot's are colored by direction.
    arrows: HashSet<(usize, usize)>,
    /// Per dot: its file has errors.
    bad: Vec<bool>,
    lit: HashSet<usize>,
    /// Hovered, else selected.
    focal: Option<usize>,
    hover: Option<usize>,
    prev_hover: Option<usize>,
    /// Eased 0..=1 progress of the hover grow and of the pick ring.
    grow: f32,
    pick: f32,
    /// The dot with the pick ring (local: the center).
    picked: Option<usize>,
    /// Local: dot 0 is the active file, ringed in the accent color.
    ring: bool,
    cam: Cam,
    edge: Hsla,
    /// Edges from the focal dot (what it uses or links).
    accent: Hsla,
    /// Edges into the focal dot (what uses or links it).
    incoming: Hsla,
    danger: Hsla,
}

/// How an edge is drawn.
enum Stroke {
    /// From the focal dot to what it uses or links.
    Out,
    /// Into the focal dot from what uses or links it.
    In,
    /// Touches the focal dot, no direction (containment).
    Near,
    Holds,
    Uses,
}

/// How much bigger a hovered dot gets.
const GROW: f32 = 0.35;
const MOTION: Duration = Duration::from_millis(180);

/// Eased (cubic out) progress of a motion started at `since`; done when none or reduce-motion.
fn eased(since: Option<Instant>, cx: &App) -> f32 {
    let t = match since {
        Some(at) if !cx.reduce_motion() => {
            (at.elapsed().as_secs_f32() / MOTION.as_secs_f32()).min(1.)
        }
        _ => 1.,
    };
    1. - (1. - t).powi(3)
}

impl Scene {
    /// Size factor of dot `i`: the hovered one grows, the one left behind shrinks back.
    fn scale(&self, i: usize) -> f32 {
        if self.hover == Some(i) {
            1. + GROW * self.grow
        } else if self.prev_hover == Some(i) {
            1. + GROW * (1. - self.grow)
        } else {
            1.
        }
    }

    fn stroke(&self, a: usize, b: usize, holds: bool) -> Stroke {
        let Some(f) = self.focal.filter(|&f| f == a || f == b) else {
            return if holds { Stroke::Holds } else { Stroke::Uses };
        };
        let other = if f == a { b } else { a };
        if self.arrows.contains(&(f, other)) {
            Stroke::Out
        } else if self.arrows.contains(&(other, f)) {
            Stroke::In
        } else {
            Stroke::Near
        }
    }

    fn paint(&self, bounds: Bounds<Pixels>, window: &mut Window, cx: &App) {
        let center = xy(bounds.center());
        let at = |i: usize| {
            let (x, y) = self.cam.to_screen(center, *self.pos.get(i)?);
            Some(point(px(x), px(y)))
        };
        let dim = !self.lit.is_empty();
        let mut tree = PathBuilder::stroke(px(1.));
        let mut uses = PathBuilder::stroke(px(1.5));
        let mut bright = PathBuilder::stroke(px(1.5));
        let mut out = PathBuilder::stroke(px(1.5));
        let mut into = PathBuilder::stroke(px(1.5));
        for (&(a, b), &holds) in self.edges.iter().zip(&self.tree) {
            let (Some(pa), Some(pb)) = (at(a), at(b)) else {
                continue;
            };
            let path = match self.stroke(a, b, holds) {
                Stroke::Out => &mut out,
                Stroke::In => &mut into,
                Stroke::Near => &mut bright,
                Stroke::Holds => &mut tree,
                Stroke::Uses => &mut uses,
            };
            path.move_to(pa);
            path.line_to(pb);
        }
        let fade = if dim { 0.3 } else { 1. };
        if let Ok(p) = tree.build() {
            window.paint_path(p, self.edge.opacity(0.45 * fade));
        }
        if let Ok(p) = uses.build() {
            window.paint_path(p, self.edge.opacity(fade));
        }
        if let Ok(p) = bright.build() {
            window.paint_path(p, self.edge);
        }
        if let Ok(p) = into.build() {
            window.paint_path(p, self.incoming);
        }
        if let Ok(p) = out.build() {
            window.paint_path(p, self.accent);
        }
        for (i, (&r, &color)) in self.radii.iter().zip(&self.colors).enumerate() {
            let Some(p) = at(i) else { continue };
            let r = (r * self.cam.zoom).max(2.) * self.scale(i);
            if self.ring && i == 0 {
                dot(window, p, r + 3., self.accent);
            }
            if self.picked == Some(i) && self.pick < 1. {
                // A ring closing in on the picked dot.
                let rr = r + 3. + 10. * (1. - self.pick);
                let b = Bounds::centered_at(p, size(px(rr * 2.), px(rr * 2.)));
                let ring = fill(b, gpui_kit::transparent_black())
                    .corner_radii(px(rr))
                    .border_widths(px(2.))
                    .border_color(self.accent.opacity(self.pick));
                window.paint_quad(ring);
            }
            let faded = dim && !self.lit.contains(&i);
            let color = if faded { color.opacity(0.25) } else { color };
            match self.icons.get(i) {
                // Too small to read when zoomed far out: a plain dot.
                Some(&icon) if r >= 4. => {
                    let side = px(r * 2.6);
                    let b = Bounds::centered_at(p, size(side, side));
                    let turn = TransformationMatrix::default();
                    // A missing asset leaves the node blank; the label still shows.
                    window.paint_svg(b, icon.into(), None, turn, color, cx).ok();
                }
                _ => dot(window, p, r, color),
            }
            if self.bad.get(i) == Some(&true) {
                let off = r * 0.75;
                dot(window, point(p.x + px(off), p.y - px(off)), 3., self.danger);
            }
        }
    }
}

fn dot(window: &mut Window, at: Point<Pixels>, r: f32, color: Hsla) {
    let b = Bounds::centered_at(at, size(px(r * 2.), px(r * 2.)));
    window.paint_quad(fill(b, color).corner_radii(px(r)));
}

impl GraphView {
    fn scene(&self, cx: &App) -> Scene {
        let pal = graph_palette(cx);
        Scene {
            pos: self.sim.positions().to_vec(),
            radii: self.radii(),
            colors: self
                .shown
                .nodes
                .iter()
                .map(|n| kind_color(n.kind, &pal))
                .collect(),
            icons: self.shown.nodes.iter().map(|n| kind_icon(n.kind)).collect(),
            edges: self.shown.edges.clone(),
            arrows: self.shown.arrows.iter().copied().collect(),
            bad: self.bad(),
            tree: self
                .shown
                .edges
                .iter()
                .map(|&(a, b)| graph::is_containment(&self.shown, a, b))
                .collect(),
            lit: self.lit(),
            focal: self.focal(),
            hover: self.hover,
            prev_hover: self.prev_hover,
            grow: eased(self.hover_at, cx),
            pick: eased(self.picked_at, cx),
            picked: match self.mode {
                Mode::Local => Some(0),
                Mode::Global => self
                    .selected
                    .as_deref()
                    .and_then(|p| self.shown.nodes.iter().position(|n| n.path == p)),
            },
            ring: self.mode == Mode::Local,
            cam: self.cam,
            edge: pal.edge,
            accent: cx.theme().primary,
            incoming: cx.theme().warning,
            danger: cx.theme().danger,
        }
    }

    /// Text under the dots that deserve one (positions from the last painted stage).
    fn labels(&self, scene: &Scene, cx: &App) -> Vec<gpui_kit::AnyElement> {
        let theme = cx.theme();
        let (fg, muted) = (theme.foreground, theme.muted_foreground);
        let bounds = self.bounds.get();
        let (ox, oy) = xy(bounds.origin);
        let center = xy(bounds.center());
        let all = self.shown.nodes.len() <= ALL_LABELS || self.cam.zoom >= 1.5;
        let nodes = self.shown.nodes.iter().zip(&scene.pos).zip(&scene.radii);
        nodes
            .enumerate()
            .filter(|(i, _)| all || scene.lit.contains(i) || (scene.ring && *i == 0))
            .map(|(i, ((n, &p), &r))| {
                let (x, y) = self.cam.to_screen(center, p);
                let strong = scene.focal == Some(i) || (scene.ring && i == 0);
                div()
                    .absolute()
                    .left(px(x - ox - LABEL_W / 2.))
                    .top(px(y - oy + (r * self.cam.zoom).max(2.) + 2.))
                    .w(px(LABEL_W))
                    .text_center()
                    .text_xs()
                    .truncate()
                    .text_color(if strong { fg } else { muted })
                    .when(scene.lit.is_empty() || scene.lit.contains(&i), |d| d)
                    .when(!scene.lit.is_empty() && !scene.lit.contains(&i), |d| {
                        d.opacity(0.4)
                    })
                    .child(SharedString::from(n.label.clone()))
                    .into_any_element()
            })
            .collect()
    }

    /// Show or hide the nodes of `kinds`.
    pub(crate) fn toggle_kinds(&mut self, kinds: &[NodeKind], cx: &mut Context<Self>) {
        if kinds.iter().any(|k| self.hidden.contains(k)) {
            self.hidden.retain(|k| !kinds.contains(k));
        } else {
            self.hidden.extend_from_slice(kinds);
        }
        self.refresh(cx);
        cx.notify();
    }

    /// Show or hide the files (and their types and members) with extension `ext`.
    pub(crate) fn toggle_lang(&mut self, ext: &'static str, cx: &mut Context<Self>) {
        if self.hidden_langs.contains(&ext) {
            self.hidden_langs.retain(|e| *e != ext);
        } else {
            self.hidden_langs.push(ext);
        }
        self.refresh(cx);
        cx.notify();
    }

    /// The empty-state text, or the toolbar (search, fit, legend, global) and the legend.
    fn overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        // With a filter on, keep the toolbar so it can be switched back.
        if self.shown.nodes.is_empty() && self.hidden.is_empty() && self.hidden_langs.is_empty() {
            let text = match (self.model.read(cx).scanning(), self.mode) {
                (true, _) => "Scanning\u{2026}",
                (false, Mode::Local) => "Open a file to see its links",
                (false, Mode::Global) => "No code or note files",
            };
            let empty = div()
                .absolute()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_color(cx.theme().muted_foreground)
                .child(text);
            return vec![empty.into_any_element()];
        }
        let search = self.search_box(window, cx);
        let button = |id: &'static str, icon: &'static str, tip: &'static str| {
            Button::new(id)
                .ghost()
                .xsmall()
                .icon(Icon::default().path(icon))
                .tooltip(tip)
        };
        let bar = h_flex()
            .absolute()
            .top_1()
            .left_1()
            .right_1()
            .gap_1()
            // Clicks here are not stage clicks (pan, select).
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .max_w(px(220.))
                    .child(Input::new(&search).xsmall().cleanable(true)),
            )
            .child(div().flex_1())
            .child(
                button("graph-fit", "icons/scan.svg", "Fit to view")
                    .on_click(cx.listener(|v, _, _, cx| v.fit(cx))),
            )
            .child(
                button("graph-legend", "icons/list-filter.svg", "Filter and legend").on_click(
                    cx.listener(|v, _, _, cx| {
                        v.legend = !v.legend;
                        cx.notify();
                    }),
                ),
            )
            .when(self.mode == Mode::Local, |d| {
                d.child(
                    button("graph-global", "icons/maximize-2.svg", "Global graph").on_click(
                        |_, window, cx| window.dispatch_action(Box::new(ToggleGlobal), cx),
                    ),
                )
            });
        let mut out = vec![bar.into_any_element()];
        if self.legend {
            out.push(legend((&self.hidden, &self.hidden_langs), cx));
        }
        out
    }
}

/// Extension of the file a node belongs to (`dir/a.go#T/m()` -> `go`).
fn extension(node_path: &str) -> Option<&str> {
    let file = node_path.split('#').next()?;
    Some(file.rsplit_once('.')?.1)
}

/// One clickable legend row per language.
fn language_rows(hidden: &[&str], cx: &mut Context<GraphView>) -> Vec<AnyElement> {
    [("java", "Java"), ("go", "Go"), ("rs", "Rust")]
        .into_iter()
        .enumerate()
        .map(|(i, (ext, label))| {
            h_flex()
                .id(("lang", i))
                .gap_2()
                .items_center()
                .cursor_pointer()
                .when(hidden.contains(&ext), |d| d.opacity(0.35))
                .child(Icon::default().path("icons/file-code.svg").xsmall())
                .child(SharedString::from(label))
                .on_click(cx.listener(move |v, _, _, cx| v.toggle_lang(ext, cx)))
                .into_any_element()
        })
        .collect()
}

/// One clickable legend row per group of kinds; a hidden group is faded.
fn filter_rows(hidden: &[NodeKind], cx: &mut Context<GraphView>) -> Vec<AnyElement> {
    use NodeKind as K;
    let pal = graph_palette(cx);
    let groups: [(&'static [NodeKind], Hsla, &str); 7] = [
        (&[K::Class], pal.class, "Class"),
        (&[K::Interface], pal.interface, "Interface"),
        (&[K::Enum, K::Record], pal.enum_, "Enum, record"),
        (&[K::Markdown, K::Text], pal.note, "Note"),
        (&[K::Method], pal.member, "Method"),
        (&[K::Field], pal.member, "Field"),
        (&[K::Folder, K::Other], pal.dir, "Folder, file"),
    ];
    groups
        .into_iter()
        .enumerate()
        .map(|(i, (kinds, color, label))| {
            let off = kinds.iter().any(|k| hidden.contains(k));
            let icon = kinds.first().map_or("", |&k| kind_icon(k));
            h_flex()
                .id(("kind", i))
                .gap_2()
                .items_center()
                .cursor_pointer()
                .when(off, |d| d.opacity(0.35))
                .child(Icon::default().path(icon).xsmall().text_color(color))
                .child(SharedString::from(label))
                .on_click(cx.listener(move |v, _, _, cx| v.toggle_kinds(kinds, cx)))
                .into_any_element()
        })
        .collect()
}

/// What the colors, rings and lines mean.
fn legend((hidden, langs): (&[NodeKind], &[&str]), cx: &mut Context<GraphView>) -> AnyElement {
    let languages = language_rows(langs, cx);
    let filters = filter_rows(hidden, cx);
    let pal = graph_palette(cx);
    let theme = cx.theme();
    let swatch = || div().flex_none().size(px(8.)).rounded_full();
    let line = |c: Hsla| div().flex_none().w(px(12.)).h(px(2.)).bg(c);
    let rows: [(AnyElement, &str); 5] = [
        (swatch().bg(theme.danger).into_any_element(), "Has errors"),
        (line(pal.edge.opacity(0.45)).into_any_element(), "Contains"),
        (line(pal.edge).into_any_element(), "Uses, links"),
        (
            line(theme.primary).into_any_element(),
            "Selected uses \u{2192}",
        ),
        (
            line(theme.warning).into_any_element(),
            "\u{2192} uses selected",
        ),
    ];
    v_flex()
        .absolute()
        // Under the toolbar.
        .top(px(32.))
        .left_1()
        .p_1()
        .gap_1()
        .text_xs()
        .bg(theme.popover)
        .border_1()
        .border_color(theme.border)
        .rounded_md()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .children(languages)
        .child(div().h(px(1.)).bg(theme.border))
        .children(filters)
        .children(rows.into_iter().map(|(sw, label)| {
            h_flex()
                .gap_2()
                .items_center()
                .child(sw)
                .child(SharedString::from(label))
        }))
        .into_any_element()
}

impl Render for GraphView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if eased(self.hover_at, cx) < 1. || eased(self.picked_at, cx) < 1. {
            window.request_animation_frame();
        }
        if !self.sim.settled() {
            self.sim.step();
            window.request_animation_frame();
            let b = self.bounds.get();
            if !self.manual && f32::from(b.size.width) > 0. {
                let stage = (f32::from(b.size.width), f32::from(b.size.height));
                self.cam = Cam::fit(self.sim.positions(), stage);
            }
        }
        let overlay = self.overlay(window, cx);
        let scene = self.scene(cx);
        let labels = self.labels(&scene, cx);
        let cell = self.bounds.clone();
        let painter = canvas(
            move |b, _, _| cell.set(b),
            move |b, (), window, cx| scene.paint(b, window, cx),
        )
        .absolute()
        .size_full();
        div()
            .id(match self.mode {
                Mode::Local => "graph-local",
                Mode::Global => "graph-global-stage",
            })
            .key_context("Graph")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .overflow_hidden()
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_move(cx.listener(Self::mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_scroll(cx.listener(Self::scroll))
            .child(painter)
            .children(labels)
            .children(overlay)
    }
}

#[cfg(test)]
mod pure_tests {
    use super::*;

    #[test]
    fn cam_round_trip_and_zoom_keeps_point() {
        let cam = Cam {
            pan: (10., -5.),
            zoom: 2.,
        };
        let c = (100., 50.);
        let s = cam.to_screen(c, (3., 4.));
        let w = cam.to_world(c, s);
        assert!((w.0 - 3.).abs() < 1e-4 && (w.1 - 4.).abs() < 1e-4);
        let z = cam.zoom_at(c, (130., 70.), 1.5);
        let before = cam.to_world(c, (130., 70.));
        let after = z.to_world(c, (130., 70.));
        assert!((before.0 - after.0).abs() < 1e-3 && (before.1 - after.1).abs() < 1e-3);
    }

    #[test]
    fn hit_picks_nearest_within_radius() {
        let cam = Cam::default();
        let pos = [(0., 0.), (20., 0.)];
        let radii = [5., 5.];
        assert_eq!(hit(cam, (0., 0.), &pos, &radii, (18., 1.)), Some(1));
        assert_eq!(hit(cam, (0., 0.), &pos, &radii, (10., 10.)), None);
    }

    #[test]
    fn fit_frames_points() {
        let cam = Cam::fit(&[(-100., 0.), (100., 0.)], (280., 400.));
        assert!(cam.zoom <= 1.0 && cam.zoom > 0.5);
        assert!(cam.pan.0.abs() < 1e-4);
    }
}
