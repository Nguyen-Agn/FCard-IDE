//! The palette: one input, the prefix picks the source (`fcard_logic::palette`), a result list.

use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use fcard_core::{
    Highlight, Location, ROW_REM, SymbolHit, Workspace, WorkspaceEvent, fade, symbol_search,
};
use fcard_io::search;
use fcard_logic::{
    fuzzy,
    outline::{Outline, Symbol, SymbolKind},
    palette::{self, Query},
    rg::Hit,
};
use gpui_kit::{
    App, AppContext as _, Context, Entity, Global, InteractiveElement as _, IntoElement,
    KeyDownEvent, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, Subscription, Task, Window,
    component::{
        ActiveTheme as _, h_flex,
        input::{Input, InputEvent, InputState},
        v_flex,
    },
    div, px, rems,
};

use crate::CloseSearch;

/// The one palette of the app (also how actions, events and tests reach it).
pub struct Handle(pub Entity<SearchView>);
impl Global for Handle {}

const FILE_ROWS: usize = 50;
const TEXT_ROWS: usize = 500;
const TEXT_DELAY: Duration = Duration::from_millis(150);

#[derive(Clone, Debug)]
pub enum Row {
    File(PathBuf, String),
    Symbol(SymbolHit),
    Text(Hit),
    /// Index into the workspace commands, title, key.
    Command(usize, &'static str, Option<String>),
    /// 0-based line of the active file.
    Line(PathBuf, u32),
}

pub struct SearchView {
    ws: Entity<Workspace>,
    pub(crate) input: Entity<InputState>,
    pub(crate) open: bool,
    /// Project files relative to `files_root`; `None` = (re)load on the next query.
    files: Option<Arc<[String]>>,
    files_root: Option<PathBuf>,
    pub(crate) rows: Vec<Row>,
    pub(crate) selected: usize,
    query_task: Option<Task<()>>,
    files_task: Option<Task<()>>,
    /// Stops the running `rg` (a newer query replaces it).
    cancel: Arc<AtomicBool>,
    _subs: Vec<Subscription>,
}

fn rel(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .into_owned()
}

impl SearchView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx));
        let subs = vec![cx.subscribe_in(
            &input,
            window,
            |v, _, ev: &InputEvent, window, cx| match ev {
                InputEvent::Change => v.query(cx),
                InputEvent::PressEnter { .. } => v.accept(v.selected, window, cx),
                // Clicked elsewhere (not another app): close, the keyboard stays where it went.
                InputEvent::Blur if window.is_window_active() => v.close(cx),
                InputEvent::Blur | InputEvent::Focus => {}
            },
        )];
        Self {
            ws: Workspace::global(cx),
            input,
            open: false,
            files: None,
            files_root: None,
            rows: Vec::new(),
            selected: 0,
            query_task: None,
            files_task: None,
            cancel: Arc::new(AtomicBool::new(false)),
            _subs: subs,
        }
    }

    pub fn on_event(&mut self, ev: &WorkspaceEvent, cx: &mut Context<Self>) {
        match ev {
            WorkspaceEvent::ProjectOpened { .. }
            | WorkspaceEvent::ProjectClosing
            | WorkspaceEvent::FilesChanged(_) => {
                self.files = None;
                self.files_task = None;
                if self.open {
                    self.query(cx);
                }
            }
            _ => {}
        }
    }

    pub fn show(&mut self, prefix: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.open = true;
        self.input.update(cx, |i, cx| {
            i.set_value(prefix.to_owned(), window, cx);
            i.focus(window, cx);
        });
        self.query(cx);
        cx.notify();
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        self.open = false;
        self.cancel.store(true, Ordering::Relaxed);
        self.query_task = None;
        self.rows.clear();
        cx.notify();
    }

    /// Close and give the keyboard back to the editor.
    pub(crate) fn hide(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close(cx);
        let editor = self
            .ws
            .read(cx)
            .active_document()
            .map(|d| d.editor().clone());
        if let Some(editor) = editor {
            editor.update(cx, |s, cx| s.focus(window, cx));
        }
    }

    fn set_rows(&mut self, rows: Vec<Row>, cx: &mut Context<Self>) {
        (self.rows, self.selected) = (rows, 0);
        cx.notify();
    }

    /// Run the query in the input; a newer query drops the older one.
    fn query(&mut self, cx: &mut Context<Self>) {
        self.cancel.store(true, Ordering::Relaxed);
        self.query_task = None;
        let text = self.input.read(cx).value().to_string();
        match palette::parse(&text) {
            Query::File(q) => self.query_files(q.to_owned(), cx),
            Query::Command(q) => self.query_commands(q, cx),
            Query::Symbol(q) => self.query_symbols(q, cx),
            Query::Text(q) => self.query_text(q.to_owned(), cx),
            Query::Line(q) => {
                let line = q.parse::<u32>().ok().and_then(|n| n.checked_sub(1));
                let path = self.ws.read(cx).active_document().map(|d| d.path.clone());
                let row = path.zip(line).map(|(p, l)| Row::Line(p, l));
                self.set_rows(row.into_iter().collect(), cx);
            }
        }
    }

    fn query_files(&mut self, q: String, cx: &mut Context<Self>) {
        let Some(root) = self.ws.read(cx).root().map(Path::to_path_buf) else {
            return self.set_rows(Vec::new(), cx);
        };
        let Some(files) = self
            .files
            .clone()
            .filter(|_| self.files_root.as_ref() == Some(&root))
        else {
            return self.load_files(root, cx);
        };
        let task = cx.background_spawn(async move {
            let found = fuzzy::rank(&q, files.iter().map(String::as_str), FILE_ROWS);
            found
                .into_iter()
                .filter_map(|(ix, _)| files.get(ix).map(|f| Row::File(root.join(f), f.clone())))
                .collect::<Vec<_>>()
        });
        self.query_task = Some(cx.spawn(async move |this, cx| {
            let rows = task.await;
            this.update(cx, |v, cx| v.set_rows(rows, cx)).ok();
        }));
    }

    /// List the project files (`rg --files`) once, then answer the current query.
    fn load_files(&mut self, root: PathBuf, cx: &mut Context<Self>) {
        if self.files_task.is_some() {
            return;
        }
        let dir = root.clone();
        let task = cx.background_spawn(async move {
            search::list_files(&dir).map(|fs| fs.iter().map(|p| rel(&dir, p)).collect::<Vec<_>>())
        });
        self.files_task = Some(cx.spawn(async move |this, cx| {
            let files = task.await.unwrap_or_else(|e| {
                log::warn!("cannot list files with rg: {e}");
                Vec::new()
            });
            this.update(cx, |v, cx| v.files_loaded(files, root, cx))
                .ok();
        }));
    }

    fn files_loaded(&mut self, files: Vec<String>, root: PathBuf, cx: &mut Context<Self>) {
        (self.files, self.files_root, self.files_task) = (Some(files.into()), Some(root), None);
        if self.open {
            self.query(cx);
        }
    }

    fn query_commands(&mut self, q: &str, cx: &mut Context<Self>) {
        let commands = self.ws.read(cx).commands();
        let titles = commands.items.iter().map(|c| c.title);
        let rows = fuzzy::rank(q, titles, usize::MAX)
            .into_iter()
            .filter_map(|(ix, _)| {
                let c = commands.items.get(ix)?;
                Some(Row::Command(
                    ix,
                    c.title,
                    commands.key_of(c.id).map(str::to_owned),
                ))
            })
            .collect();
        self.set_rows(rows, cx);
    }

    fn query_symbols(&mut self, q: &str, cx: &mut Context<Self>) {
        let q = q.trim();
        if q.is_empty() {
            return self.set_rows(Vec::new(), cx);
        }
        // Used when the language server is missing, not ready or finds nothing (design 7.8).
        let ws = self.ws.read(cx);
        let local = outline_hits(
            q,
            ws.documents()
                .iter()
                .filter_map(|d| Some((d.path.as_path(), ws.outline(&d.path)?))),
        );
        let Some(source) = symbol_search(cx) else {
            return self.set_rows(local.into_iter().map(Row::Symbol).collect(), cx);
        };
        let task = source.search(q, cx);
        self.query_task = Some(cx.spawn(async move |this, cx| {
            let hits = task.await.unwrap_or_else(|e| {
                log::warn!("symbol search failed: {e:#}");
                Vec::new()
            });
            let hits = if hits.is_empty() { local } else { hits };
            this.update(cx, |v, cx| {
                v.set_rows(hits.into_iter().map(Row::Symbol).collect(), cx);
            })
            .ok();
        }));
    }

    fn query_text(&mut self, q: String, cx: &mut Context<Self>) {
        let root = self.ws.read(cx).root().map(Path::to_path_buf);
        let Some(root) = root.filter(|_| !q.is_empty()) else {
            return self.set_rows(Vec::new(), cx);
        };
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel = cancel.clone();
        self.query_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(TEXT_DELAY).await;
            let hits = cx
                .background_spawn(async move { search::grep(&root, &q, TEXT_ROWS, &cancel) })
                .await
                .unwrap_or_else(|e| {
                    log::warn!("text search failed: {e}");
                    Vec::new()
                });
            this.update(cx, |v, cx| {
                v.set_rows(hits.into_iter().map(Row::Text).collect(), cx);
            })
            .ok();
        }));
    }

    /// Open row `ix` and close the palette. A method found by `@` opens in function focus.
    pub(crate) fn accept(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.rows.get(ix).cloned() else {
            return;
        };
        self.hide(window, cx);
        let ws = self.ws.clone();
        match row {
            Row::File(path, _) => ws.update(cx, |ws, cx| ws.open_path(path, window, cx)),
            Row::Text(hit) => {
                let loc = Location::line(hit.path, hit.line);
                ws.update(cx, |ws, cx| ws.open_location(&loc, true, window, cx));
            }
            Row::Symbol(hit) => open_symbol(&ws, hit, window, cx),
            Row::Line(path, line) => {
                let loc = Location::line(path, line);
                ws.update(cx, |ws, cx| ws.open_location(&loc, true, window, cx));
            }
            Row::Command(ix, ..) => {
                let action = ws
                    .read(cx)
                    .commands()
                    .items
                    .get(ix)
                    .map(|c| c.action.boxed_clone());
                if let Some(action) = action {
                    window.dispatch_action(action, cx);
                }
            }
        }
    }

    fn on_key(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) {
        let n = self.rows.len();
        let sel = match ev.keystroke.key.as_str() {
            "down" if n > 0 => (self.selected + 1) % n,
            "up" if n > 0 => (self.selected + n - 1) % n,
            _ => return,
        };
        self.selected = sel;
        cx.stop_propagation();
        cx.notify();
    }
}

/// Symbols of the given outlines whose name matches `q`, best first, at most [`FILE_ROWS`].
pub(crate) fn outline_hits<'a>(
    q: &str,
    outlines: impl Iterator<Item = (&'a Path, &'a Outline)>,
) -> Vec<SymbolHit> {
    fn walk(
        q: &str,
        path: &Path,
        container: &str,
        syms: &[Symbol],
        out: &mut Vec<(i64, SymbolHit)>,
    ) {
        for s in syms {
            if let Some((score, _)) = fuzzy::score(q, &s.name) {
                let location = Location {
                    path: path.to_owned(),
                    line: *s.lines.start(),
                    symbol: None,
                };
                let hit = SymbolHit {
                    name: s.name.clone(),
                    container: container.to_owned(),
                    kind: s.kind,
                    location,
                };
                out.push((score, hit));
            }
            walk(q, path, &s.name, &s.children, out);
        }
    }
    let mut out = Vec::new();
    for (path, outline) in outlines {
        walk(q, path, "", &outline.symbols, &mut out);
    }
    out.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.name.cmp(&b.1.name)));
    out.into_iter().take(FILE_ROWS).map(|(_, h)| h).collect()
}

fn open_symbol(ws: &Entity<Workspace>, hit: SymbolHit, window: &mut Window, cx: &mut App) {
    let loc = hit.location;
    if !matches!(hit.kind, SymbolKind::Method | SymbolKind::Constructor) {
        ws.update(cx, |ws, cx| ws.open_location(&loc, true, window, cx));
        return;
    }
    let task = ws.read(cx).member_at(&loc.path, loc.line, cx);
    let ws = ws.clone();
    window
        .spawn(cx, async move |cx| {
            let member = task.await;
            cx.update(|window, cx| {
                ws.update(cx, |ws, cx| match member {
                    Some(sym) => ws.open_symbol(loc.path, sym, window, cx),
                    None => ws.open_location(&loc, true, window, cx),
                });
            })
            .ok();
        })
        .detach();
}

fn row_text(row: &Row) -> (SharedString, SharedString) {
    match row {
        Row::File(_, rel) => (rel.clone().into(), SharedString::default()),
        Row::Symbol(h) => (h.name.clone().into(), h.container.clone().into()),
        Row::Text(h) => {
            let name = h
                .path
                .file_name()
                .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
            (
                h.text.trim().to_owned().into(),
                format!("{name}:{}", h.line + 1).into(),
            )
        }
        Row::Line(_, line) => (
            format!("Go to line {}", line + 1).into(),
            SharedString::default(),
        ),
        Row::Command(_, title, key) => ((*title).into(), key.clone().unwrap_or_default().into()),
    }
}

impl Render for SearchView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.open {
            return div().into_any_element();
        }
        let theme = cx.theme();
        let (bg, border, muted, sel_bg) = (
            theme.background,
            theme.border,
            theme.muted_foreground,
            theme.accent,
        );
        let mut rows = Vec::with_capacity(self.rows.len());
        for (i, row) in self.rows.iter().enumerate() {
            let (main, side) = row_text(row);
            let open = cx.listener(move |v, _, window, cx| v.accept(i, window, cx));
            let el = h_flex()
                .id(("row", i))
                .px_1()
                .h(rems(ROW_REM))
                .items_center()
                .gap_2()
                .justify_between()
                .rounded_sm()
                .child(
                    div()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(main),
                )
                .child(div().flex_none().text_color(muted).child(side))
                .on_click(open);
            let look = Highlight {
                color: sel_bg,
                selected: i == self.selected,
            };
            rows.push(fade(("row", i), el, look, window, cx));
        }
        let panel = v_flex()
            .id("search")
            .key_context("Search")
            .w(px(640.))
            .max_h(px(440.))
            .bg(bg)
            .border_1()
            .border_color(border)
            .rounded_md()
            .shadow_lg()
            .p_1()
            // The wheel scrolls the list only, not the editor underneath.
            .occlude()
            .capture_key_down(cx.listener(|v, ev: &KeyDownEvent, _, cx| v.on_key(ev, cx)))
            .on_action(cx.listener(|v, _: &CloseSearch, window, cx| v.hide(window, cx)))
            .child(Input::new(&self.input))
            .child(v_flex().id("rows").overflow_y_scroll().children(rows));
        div()
            .absolute()
            .top(px(48.))
            .left_0()
            .right_0()
            .flex()
            .justify_center()
            .child(panel)
            .into_any_element()
    }
}
