//! The panel view: model of the current class (from core events) and its rows.

use std::path::{Path, PathBuf};

use fcard_core::{Highlight, Location, ROW_REM, Workspace, WorkspaceEvent, appear, fade};
use fcard_io::fs;
use fcard_logic::focus::{delete_span, method_stub};
use fcard_logic::markdown::{self, Heading};
use fcard_logic::outline::{Member, Symbol, SymbolKind, SymbolPath, TypeView, uses_identifier};
use gpui_kit::{
    AnimationExt as _, App, Context, Entity, Global, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
    component::{
        ActiveTheme as _, Icon, h_flex,
        menu::{ContextMenuExt as _, PopupMenuItem},
        v_flex,
    },
    div,
    prelude::*,
    px, rems,
};

/// The one panel of the app (also how events and tests reach it).
pub struct Handle(pub Entity<PanelView>);
impl Global for Handle {}

pub struct PanelView {
    ws: Entity<Workspace>,
    exclude: Vec<String>,
    pub(crate) path: Option<PathBuf>,
    symbol: Option<SymbolPath>,
    pub(crate) view: Option<TypeView>,
    /// Paths of members used by the focused method.
    pub(crate) used: Vec<SymbolPath>,
    /// Path of the focused member (prefix of the cursor symbol).
    pub(crate) focused: Option<SymbolPath>,
    /// (class name, file) for each used class that exists as a file.
    pub(crate) links: Vec<(String, PathBuf)>,
    /// Types of this file linked to the shown one: the enclosing type and those it uses.
    pub(crate) local: Vec<(String, SymbolPath)>,
    files: Vec<PathBuf>,
    indexed: bool,
    /// Headings of the active markdown file (empty for other files).
    pub(crate) headings: Vec<Heading>,
}

// shortcut: stem-based lookup, replace with ProjectFacts.class_index in M3/M4
/// Every file under `root` (background executor); the panel matches stem + extension.
fn walk(root: &Path, exclude: &[String]) -> Vec<PathBuf> {
    let (mut files, mut todo) = (Vec::new(), vec![root.to_path_buf()]);
    while let Some(dir) = todo.pop() {
        for e in fs::list_dir(&dir, exclude).unwrap_or_default() {
            if e.is_dir {
                todo.push(e.path);
            } else {
                files.push(e.path);
            }
        }
    }
    files
}

impl PanelView {
    pub fn new(exclude: Vec<String>, cx: &mut Context<Self>) -> Self {
        Self {
            ws: Workspace::global(cx),
            exclude,
            path: None,
            symbol: None,
            view: None,
            used: Vec::new(),
            focused: None,
            links: Vec::new(),
            local: Vec::new(),
            files: Vec::new(),
            indexed: false,
            headings: Vec::new(),
        }
    }

    pub fn on_event(&mut self, ev: &WorkspaceEvent, cx: &mut Context<Self>) {
        match ev {
            WorkspaceEvent::LocationChanged(loc) => {
                self.path = Some(loc.path.clone());
                self.symbol.clone_from(&loc.symbol);
                if !self.indexed {
                    self.reindex(cx);
                }
                self.refresh(cx);
            }
            WorkspaceEvent::DocumentOpened(_)
            | WorkspaceEvent::DocumentSaved(_)
            | WorkspaceEvent::DocumentEdited { .. } => self.refresh_headings(cx),
            WorkspaceEvent::OutlineChanged(p) if self.path.as_ref() == Some(p) => self.refresh(cx),
            WorkspaceEvent::ProjectOpened { .. } | WorkspaceEvent::FilesChanged(_) => {
                self.reindex(cx);
            }
            WorkspaceEvent::SettingsChanged(s) => self.exclude.clone_from(&s.files_exclude),
            WorkspaceEvent::DocumentClosed(_) | WorkspaceEvent::ProjectClosing => self.clear(cx),
            _ => {}
        }
    }

    fn clear(&mut self, cx: &mut Context<Self>) {
        if self.ws.read(cx).active_document().is_none() {
            (self.path, self.symbol) = (None, None);
            self.refresh(cx);
        }
    }

    fn reindex(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.ws.read(cx).root().map(Path::to_path_buf) else {
            return;
        };
        self.indexed = true;
        let exclude = self.exclude.clone();
        let task = cx.background_spawn(async move { walk(&root, &exclude) });
        cx.spawn(async move |this, cx| {
            let files = task.await;
            this.update(cx, |v, cx| {
                v.files = files;
                v.refresh(cx);
            })
            .ok();
        })
        .detach();
    }

    /// Recompute class, focus, used members and links from the workspace.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        let ws = self.ws.read(cx);
        let (mut view, mut used, mut focused) = (None, Vec::new(), None);
        // No symbol (tab switch, cursor outside members): show the file's first type.
        let none = SymbolPath::new();
        let sym = self.symbol.as_ref().unwrap_or(&none);
        if let Some(path) = &self.path
            && let Some(outline) = ws.outline(path)
            && let Some(found) = outline
                .find(sym)
                .or_else(|| outline.symbols.iter().find(|s| s.kind.is_type()))
                .or_else(|| outline.symbols.first())
        {
            view = ws.type_view_at(path, found.range.start, cx);
            let members = view.iter().flat_map(|v| v.fields.iter().chain(&v.methods));
            focused = members.clone().find(|m| sym.starts_with(&m.path)).cloned();
            let body = focused.as_ref().filter(|m| is_fn(m)).and_then(|m| {
                let range = outline.find(&m.path)?.range.clone();
                ws.text(path, cx)?.get(range).map(str::to_owned)
            });
            if let (Some(body), Some(f)) = (body, &focused) {
                used = members
                    .filter(|m| m.path != f.path && uses_identifier(&body, &m.name))
                    .map(|m| m.path.clone())
                    .collect();
            }
        }
        let local = view.as_ref().map_or_else(Vec::new, |v| {
            let outline = self.path.as_ref().and_then(|p| ws.outline(p));
            outline.map_or_else(Vec::new, |o| local_types(&o.symbols, v))
        });
        self.local = local;
        self.refresh_headings(cx);
        self.links = self.links_of(view.as_ref());
        self.focused = focused.map(|m| m.path);
        (self.view, self.used) = (view, used);
        cx.notify();
    }

    /// Parse the active markdown text on the background executor (no file I/O: the text is in memory).
    fn refresh_headings(&mut self, cx: &mut Context<Self>) {
        let is_md = self
            .path
            .as_deref()
            .and_then(Path::extension)
            .is_some_and(|e| e == "md");
        let text = self
            .path
            .as_ref()
            .filter(|_| is_md)
            .and_then(|p| self.ws.read(cx).text(p, cx));
        let Some(text) = text else {
            self.headings.clear();
            return;
        };
        let task = cx.background_spawn(async move { markdown::headings(&text) });
        cx.spawn(async move |this, cx| {
            let headings = task.await;
            this.update(cx, |v, cx| {
                v.headings = headings;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Clickable outline of the active markdown file, indented by level.
    fn heading_rows(&self) -> Vec<(usize, gpui_kit::Stateful<gpui_kit::Div>)> {
        self.headings
            .iter()
            .enumerate()
            .map(|(i, h)| {
                let (path, line, ws) = (self.path.clone(), h.line, self.ws.clone());
                let row = div()
                    .id(2000 + i)
                    .h(rems(ROW_REM))
                    .flex()
                    .items_center()
                    .pl(px(6. + 10. * f32::from(h.level.saturating_sub(1))))
                    .child(SharedString::from(h.title.clone()))
                    .on_click(move |_, window, cx| {
                        open_line(&ws, path.clone(), line, window, cx);
                    });
                (2000 + i, row)
            })
            .collect()
    }

    fn links_of(&self, view: Option<&TypeView>) -> Vec<(String, PathBuf)> {
        let ext = self.path.as_deref().and_then(Path::extension);
        let found = |name: &String| {
            self.files
                .iter()
                .find(|f| {
                    f.file_stem().is_some_and(|s| s == name.as_str())
                        && f.extension() == ext
                        && Some(f.as_path()) != self.path.as_deref()
                })
                .map(|f| (name.clone(), f.clone()))
        };
        view.map_or_else(Vec::new, |v| v.uses.iter().filter_map(found).collect())
    }
}

/// A click on an attribute or function: the focus extra reacts to the symbol location.
pub(crate) fn open_member(
    ws: &Entity<Workspace>,
    path: Option<PathBuf>,
    sym: SymbolPath,
    window: &mut Window,
    cx: &mut App,
) {
    if let Some(path) = path {
        ws.update(cx, |ws, cx| ws.open_symbol(path, sym, window, cx));
    }
}

/// A click on a heading: open the file at its line.
fn open_line(
    ws: &Entity<Workspace>,
    path: Option<PathBuf>,
    line: usize,
    window: &mut Window,
    cx: &mut App,
) {
    if let Some(p) = path {
        let line = u32::try_from(line).unwrap_or(u32::MAX);
        ws.update(cx, |ws, cx| {
            ws.open_location(&Location::line(p, line), true, window, cx);
        });
    }
}

fn is_fn(m: &Member) -> bool {
    matches!(m.kind, SymbolKind::Method | SymbolKind::Constructor)
}

/// Right click: quick actions that keep the function focus. `doomed` is the focused function.
fn quick_menu(
    body: gpui_kit::Stateful<gpui_kit::Div>,
    path: Option<&Path>,
    doomed: Option<(String, SymbolPath)>,
    me: Entity<PanelView>,
) -> gpui_kit::AnyElement {
    // The stub is Java syntax.
    let java = path.and_then(Path::extension).is_some_and(|e| e == "java");
    if !java && doomed.is_none() {
        return body.into_any_element();
    }
    body.context_menu(move |mut menu, _, _| {
        if java {
            let me = me.clone();
            menu = menu.item(
                PopupMenuItem::new("New Method").on_click(move |_, window, cx| {
                    me.update(cx, |v, cx| v.new_method(window, cx));
                }),
            );
        }
        if let Some((name, sym)) = doomed.clone() {
            let me = me.clone();
            let item = PopupMenuItem::new(format!("Delete {name}"));
            menu = menu.item(item.on_click(move |_, window, cx| {
                me.update(cx, |v, cx| v.delete_function(&sym, window, cx));
            }));
        }
        menu
    })
    .into_any_element()
}

/// A member as name, muted middle (method parameters) and muted right part (type).
pub(crate) fn parts(m: &Member) -> (String, String, String) {
    if !is_fn(m) {
        return (m.name.clone(), String::new(), m.detail.clone());
    }
    match m.detail.rsplit_once(" : ") {
        Some((params, ret)) => (m.name.clone(), params.to_owned(), ret.to_owned()),
        None => (m.name.clone(), m.detail.clone(), String::new()),
    }
}

fn kind_icon(m: &Member) -> &'static str {
    match m.kind {
        SymbolKind::Constructor => "icons/hammer.svg",
        SymbolKind::Method => "icons/square-function.svg",
        _ => "icons/variable.svg",
    }
}

/// Colors a member row needs.
#[derive(Clone, Copy)]
struct Ink {
    fg: Hsla,
    muted: Hsla,
    accent: Hsla,
}

/// A clickable row before its hover fade: id, element, lit (focused).
type Row = (usize, gpui_kit::Stateful<gpui_kit::Div>, bool);

/// `icon name(params)        type`: focused = accent bar + soft bg; used by it = accent name;
/// static = italic.
fn member_row(m: &Member, focused: bool, used: bool, ink: Ink) -> gpui_kit::Div {
    let (name, params, ty) = parts(m);
    let icon_color = if focused || used {
        ink.accent
    } else {
        ink.muted
    };
    h_flex()
        .h(rems(ROW_REM))
        .w_full()
        .px_1()
        .gap_1()
        .border_l_2()
        .border_color(if focused {
            ink.accent
        } else {
            gpui_kit::transparent_black()
        })
        .when(m.is_static, gpui_kit::Styled::italic)
        .child(
            Icon::default()
                .path(kind_icon(m))
                .size(px(13.))
                .text_color(icon_color),
        )
        .child(
            div()
                .flex_none()
                .text_color(if used { ink.accent } else { ink.fg })
                .child(SharedString::from(name)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(ink.muted)
                .child(SharedString::from(params)),
        )
        .child(
            div()
                .flex_none()
                .text_color(ink.muted)
                .child(SharedString::from(ty)),
        )
}

/// Slide and fade the panel's content in (nothing moves when animations are off).
fn slide_in(key: SharedString, content: gpui_kit::Div) -> impl IntoElement {
    content.with_animation(key, appear(), |el, t| el.opacity(t).ml(px(12. * (1. - t))))
}

/// `icon name`: a USES row.
fn link_row(icon: &'static str, name: &str, color: Hsla) -> gpui_kit::Div {
    h_flex()
        .h(rems(ROW_REM))
        .px_1p5()
        .gap_1()
        .child(Icon::default().path(icon).size(px(13.)).text_color(color))
        .child(SharedString::from(name.to_owned()))
}

/// `FIELDS  2`: a small muted group title.
fn section(title: &str, count: usize, muted: Hsla) -> gpui_kit::Div {
    div()
        .px_1p5()
        .pt_1()
        .text_xs()
        .text_color(muted)
        .child(SharedString::from(format!("{title}  {count}")))
}

impl Render for PanelView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        // Focused: accent-soft row with an accent bar (like the active tab); used: accent text.
        let (focus_bg, accent, border) = (theme.list_active, theme.primary, theme.border);
        // A hairline between header, fields, methods and links.
        let rule = || div().my_1p5().h(px(1.)).bg(border);
        let body = v_flex()
            .id("panel")
            .size_full()
            .overflow_y_scroll()
            .px_1()
            .py_1p5()
            .gap_0p5();
        // Every row fades in on hover; the focused member stays lit.
        let hover = |focused: bool| Highlight {
            color: focus_bg,
            selected: focused,
        };
        let Some(tv) = &self.view else {
            let rows: Vec<_> = self
                .heading_rows()
                .into_iter()
                .map(|(id, row)| fade(id, row, hover(false), window, cx))
                .collect();
            return body.children(rows).into_any_element();
        };
        let ink = Ink {
            fg: theme.foreground,
            muted: theme.muted_foreground,
            accent,
        };
        let lit = |rows: Vec<Row>, window: &mut Window, cx: &mut App| {
            rows.into_iter()
                .map(|(id, row, on)| fade(id, row, hover(on), window, cx))
                .collect::<Vec<_>>()
        };
        let [fields, methods, links] = self.type_rows(tv, ink);
        let (fields, methods, links) = (
            lit(fields, window, cx),
            lit(methods, window, cx),
            lit(links, window, cx),
        );
        let n_links = self.local.len() + self.links.len();
        let (n_fields, n_methods) = (tv.fields.len(), tv.methods.len());
        let name = tv.name.clone();
        let me = cx.entity();
        // A new key (another type, a member added or removed) plays the entrance again.
        let key = SharedString::from(format!("panel-{name}-{n_fields}-{n_methods}"));
        let content = v_flex()
            .gap_0p5()
            .child(
                h_flex()
                    .px_1p5()
                    .gap_1()
                    .font_weight(gpui_kit::FontWeight::BOLD)
                    .child(
                        Icon::default()
                            .path("icons/box.svg")
                            .size(px(14.))
                            .text_color(accent),
                    )
                    .child(name),
            )
            .when(n_fields > 0, |d| {
                d.child(rule())
                    .child(section("FIELDS", n_fields, ink.muted))
                    .children(fields)
            })
            .when(n_methods > 0, |d| {
                d.child(rule())
                    .child(section("METHODS", n_methods, ink.muted))
                    .children(methods)
            })
            .when(n_links > 0, |d| {
                d.child(rule())
                    .child(section("USES", n_links, ink.muted))
                    .children(links)
            });
        let body = body.child(slide_in(key, content));
        let doomed = tv
            .methods
            .iter()
            .find(|m| self.focused.as_ref() == Some(&m.path))
            .map(|m| (m.name.clone(), m.path.clone()));
        quick_menu(body, self.path.as_deref(), doomed, me)
    }
}

impl PanelView {
    /// Field, method and link rows of `tv`, clickable, not yet faded.
    fn type_rows(&self, tv: &TypeView, ink: Ink) -> [Vec<Row>; 3] {
        let ws = &self.ws;
        let member = |ix: usize, m: &Member| {
            let (path, sym) = (self.path.clone(), m.path.clone());
            let ws = ws.clone();
            let focused = self.focused.as_ref() == Some(&m.path);
            let used = self.used.contains(&m.path);
            let row = member_row(m, focused, used, ink)
                .id(ix)
                .on_click(move |_, window, cx| {
                    open_member(&ws, path.clone(), sym.clone(), window, cx);
                });
            (ix, row, focused)
        };
        let fields: Vec<_> = tv
            .fields
            .iter()
            .enumerate()
            .map(|(i, m)| member(i, m))
            .collect();
        let methods: Vec<_> = tv
            .methods
            .iter()
            .enumerate()
            .map(|(i, m)| member(500 + i, m))
            .collect();
        let links: Vec<_> = self
            .links
            .iter()
            .enumerate()
            .map(|(i, (name, file))| {
                let (file, ws) = (file.clone(), ws.clone());
                let row = link_row("icons/file-code.svg", name, ink.muted)
                    .id(1000 + i)
                    .on_click(move |_, window, cx| {
                        let f = file.clone();
                        ws.update(cx, |ws, cx| ws.open_path(f, window, cx));
                    });
                (1000 + i, row, false)
            })
            .collect();
        let local = self.local.iter().enumerate().map(|(i, (name, sym))| {
            let (path, sym, ws) = (self.path.clone(), sym.clone(), ws.clone());
            let row = link_row("icons/box.svg", name, ink.muted)
                .id(1500 + i)
                .on_click(move |_, window, cx| {
                    open_member(&ws, path.clone(), sym.clone(), window, cx);
                });
            (1500 + i, row, false)
        });
        [fields, methods, local.chain(links).collect()]
    }

    /// Remove a function (undo with Ctrl+Z) and show its type.
    pub(crate) fn delete_function(
        &mut self,
        sym: &[String],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(path), Some(tv)) = (self.path.clone(), &self.view) else {
            return;
        };
        let (sym, owner) = (sym.to_vec(), tv.path.clone());
        self.ws.update(cx, |ws, cx| {
            let Some(text) = ws.text(&path, cx) else {
                return;
            };
            // A stale outline has wrong offsets: do nothing until the parse catches up.
            let fresh = ws
                .outline(&path)
                .filter(|o| ws.document(&path).is_some_and(|d| d.version == o.version));
            let Some(span) = fresh
                .and_then(|o| o.find(&sym))
                .and_then(|s| delete_span(&text, s))
            else {
                return;
            };
            let Some(editor) = ws.document(&path).map(|d| d.editor().clone()) else {
                return;
            };
            editor.update(cx, |s, cx| {
                s.focus(window, cx);
                s.set_selected_range(span, cx);
                s.replace("", window, cx);
            });
            cx.defer_in(window, move |ws, window, cx| {
                ws.open_symbol(path, owner, window, cx);
            });
        });
    }

    /// Add an empty method to the shown type and focus it, name selected.
    pub(crate) fn new_method(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(path), Some(tv)) = (self.path.clone(), &self.view) else {
            return;
        };
        let mut sym = tv.path.clone();
        let is_static = tv.methods.iter().any(|m| m.is_static);
        self.ws.update(cx, |ws, cx| {
            let Some(text) = ws.text(&path, cx) else {
                return;
            };
            // A stale outline has wrong offsets: do nothing until the parse catches up.
            let fresh = ws
                .outline(&path)
                .filter(|o| ws.document(&path).is_some_and(|d| d.version == o.version));
            let Some(stub) = fresh
                .and_then(|o| o.find(&sym))
                .and_then(|class| method_stub(&text, class, is_static))
            else {
                return;
            };
            let Some(editor) = ws.document(&path).map(|d| d.editor().clone()) else {
                return;
            };
            editor.update(cx, |s, cx| {
                s.set_selected_range(stub.at..stub.at, cx);
                s.insert(stub.text, window, cx);
                s.focus(window, cx);
                s.set_selected_range(stub.name, cx);
            });
            sym.push(stub.key);
            // Deferred: the edit must bump the document version first, or the old outline
            // still looks current and the focus misses the new method.
            cx.defer_in(window, move |ws, window, cx| {
                ws.open_symbol(path, sym, window, cx);
            });
        });
    }
}

/// The type enclosing `view` and the types of this file it refers to.
fn local_types(symbols: &[Symbol], view: &TypeView) -> Vec<(String, SymbolPath)> {
    fn walk(
        level: &[Symbol],
        at: &mut SymbolPath,
        view: &TypeView,
        out: &mut Vec<(String, SymbolPath)>,
    ) {
        for s in level.iter().filter(|s| s.kind.is_type()) {
            at.push(s.key.clone());
            let outer = at.len() + 1 == view.path.len() && view.path.starts_with(at);
            if *at != view.path && (outer || view.uses.contains(&s.name)) {
                out.push((s.name.clone(), at.clone()));
            }
            walk(&s.children, at, view, out);
            at.pop();
        }
    }
    let mut out = Vec::new();
    walk(symbols, &mut Vec::new(), view, &mut out);
    // A Rust type and its `impl` blocks share a name: one row.
    let mut seen = std::collections::HashSet::new();
    out.retain(|(name, _)| *name != view.name && seen.insert(name.clone()));
    out
}
