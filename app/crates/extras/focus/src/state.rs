//! Focus state per document and the rules of design 6.3.

use std::{
    cell::RefCell,
    collections::HashMap,
    fmt::Write as _,
    ops::RangeInclusive,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
};

use fcard_core::{Banner, BannerAction, Location, Workspace, WorkspaceEvent};
use fcard_logic::{
    focus::{LineEdit, map_lines, member_span, reidentify},
    outline::{Outline, SymbolKind, SymbolPath},
};
use gpui_kit::{
    App, ClipboardItem, Context, Focusable as _, Global, SharedString, Subscription, Window,
    base::input::DiagnosticSeverity, component::input::RopeExt as _,
};

type Range = RangeInclusive<u32>;

pub struct Shared(pub Rc<RefCell<State>>);
impl Global for Shared {}

struct Entry {
    kind: SymbolKind,
    name: String,
    /// The visible range as this extra last mapped it.
    range: Range,
    /// Lines changed outside the range since focusing.
    outside: u32,
    /// Errors outside the range, as the banner last showed them (U7).
    errors: usize,
    /// Diagnostics arrive later than edits: recount when the editor changes.
    _diag: Option<Subscription>,
}

pub struct State {
    entries: HashMap<PathBuf, Entry>,
    /// Focus requests waiting for a fresh outline (document still loading or re-parsing).
    pending: HashMap<PathBuf, SymbolPath>,
    /// Session: the focused symbol of each document, restored on reopen.
    remembered: HashMap<String, Vec<String>>,
    /// `outside` count handed to the next `focus` (a re-target keeps it).
    carry: u32,
}

/// Run `f` with the state and the workspace.
pub fn with_state<R>(
    window: &mut Window,
    cx: &mut App,
    f: impl FnOnce(&mut State, &mut Workspace, &mut Window, &mut Context<Workspace>) -> R,
) -> R {
    let st = cx.global::<Shared>().0.clone();
    Workspace::global(cx).update(cx, |ws, cx| f(&mut st.borrow_mut(), ws, window, cx))
}

/// The editor changed (maybe new diagnostics): redraw the banner when the hidden count moved.
fn refresh_errors(ws: &mut Workspace, path: &Path, cx: &mut Context<Workspace>) {
    let st = cx.global::<Shared>().0.clone();
    // Busy state: the running handler sets the banner itself.
    let Ok(mut st) = st.try_borrow_mut() else {
        return;
    };
    let now = ws
        .visible_lines(path)
        .map(|r| hidden_errors(ws, path, &r, cx));
    if st.entries.get(path).is_some_and(|e| Some(e.errors) != now) {
        st.banner(ws, path, cx);
    }
}

/// Errors whose first line is hidden by the focus on `shown` (line 0 always shows).
fn hidden_errors(ws: &Workspace, path: &Path, shown: &Range, cx: &App) -> usize {
    let Some(doc) = ws.document(path) else {
        return 0;
    };
    doc.editor().read(cx).diagnostics().map_or(0, |set| {
        set.range(0..usize::MAX)
            .filter(|d| d.severity == DiagnosticSeverity::Error)
            .filter(|d| {
                let line = d.diagnostic.range.start.line;
                line != 0 && !shown.contains(&line)
            })
            .count()
    })
}

/// The outline, only when it was parsed from the current text.
fn fresh<'a>(ws: &'a Workspace, path: &Path) -> Option<&'a Outline> {
    let outline = ws.outline(path)?;
    (ws.document(path)?.version == outline.version).then_some(outline)
}

fn is_type(kind: SymbolKind) -> bool {
    matches!(
        kind,
        SymbolKind::Package
            | SymbolKind::Class
            | SymbolKind::Interface
            | SymbolKind::Enum
            | SymbolKind::Record
    )
}

/// The member to show after a re-parse. The caret decides: half-typed code can stretch a member
/// over its neighbours, so line overlap alone may pick a member the user is not in.
fn retarget(ws: &Workspace, path: &Path, kind: SymbolKind, cx: &App) -> Option<SymbolPath> {
    // Broken parse: spans are guesses that flicker per keystroke; edits already move the range.
    // shortcut: a file with a lasting syntax error never re-targets (rename, new javadoc) until fixed.
    let outline = fresh(ws, path).filter(|o| !o.has_errors)?;
    let editor = ws.document(path)?.editor().read(cx);
    if !is_type(kind)
        && let Some((p, s)) = outline.at(editor.cursor())
        && !is_type(s.kind)
    {
        return Some(p);
    }
    // Caret in the javadoc, or a focused type: match by lines, but never hide the caret.
    let found = reidentify(outline, &ws.visible_lines(path)?, kind)?;
    let sym = outline.find(&found)?;
    if is_type(sym.kind) != is_type(kind) {
        return None; // a method never turns into its class mid-typing
    }
    let span = member_span(&ws.text(path, cx)?, sym);
    let line = editor.cursor_position().line;
    (line == 0 || span.contains(&line)).then_some(found)
}

/// Is this edit outside `range`? An insertion (`removed == 0`) at `start` goes before that line.
fn outside(range: &Range, e: &LineEdit) -> bool {
    let (first, last) = (*range.start(), *range.end());
    if e.removed == 0 {
        !(first < e.start && e.start <= last)
    } else {
        e.start.saturating_add(e.removed) <= first || e.start > last
    }
}

impl State {
    pub fn new(remembered: HashMap<String, Vec<String>>) -> Self {
        Self {
            entries: HashMap::new(),
            pending: HashMap::new(),
            remembered,
            carry: 0,
        }
    }

    pub fn name_of(&self, path: &Path) -> Option<String> {
        self.entries.get(path).map(|e| e.name.clone())
    }

    pub fn on_event(
        &mut self,
        ws: &mut Workspace,
        ev: &WorkspaceEvent,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) {
        match ev {
            WorkspaceEvent::SymbolOpened(Location {
                path,
                symbol: Some(s),
                ..
            }) => {
                self.pending.insert(path.clone(), s.clone());
                self.apply_pending(ws, path, window, cx);
            }
            WorkspaceEvent::OutlineChanged(path) => self.outline_changed(ws, path, window, cx),
            WorkspaceEvent::LocationChanged(loc) => self.follow(ws, loc, window, cx),
            WorkspaceEvent::DocumentEdited { id, lines, .. } => self.edited(ws, id, lines, cx),
            WorkspaceEvent::DocumentClosed(id) => {
                self.entries.remove(id);
                self.pending.remove(id);
            }
            WorkspaceEvent::SymbolOpened(_)
            | WorkspaceEvent::ProjectOpened { .. }
            | WorkspaceEvent::ProjectClosing
            | WorkspaceEvent::DocumentOpened(_)
            | WorkspaceEvent::DocumentSaved(_)
            | WorkspaceEvent::FilesChanged(_)
            | WorkspaceEvent::SettingsChanged(_) => {}
        }
    }

    /// Alt+F: member under the cursor <-> whole file.
    pub fn toggle(&mut self, ws: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
        let Some(doc) = ws.active_document() else {
            return;
        };
        let path = doc.path.clone();
        if self.entries.contains_key(&path) {
            return self.unfocus(ws, &path, window, cx);
        }
        let byte = doc.editor().read(cx).cursor();
        let at = fresh(ws, &path)
            .and_then(|o| o.at(byte))
            .map(|(sym, _)| sym);
        if let Some(sym) = at {
            self.focus(ws, (&path, sym), window, cx);
        }
    }

    /// Esc: leave focus, only when the editor has the keyboard.
    pub fn exit(&mut self, ws: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
        let Some(doc) = ws.active_document() else {
            return;
        };
        let path = doc.path.clone();
        if doc.editor().read(cx).focus_handle(cx).is_focused(window) {
            self.unfocus(ws, &path, window, cx);
        }
    }

    fn focus(
        &mut self,
        ws: &mut Workspace,
        (path, sym_path): (&Path, SymbolPath),
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) {
        let Some(text) = ws.text(path, cx) else {
            return;
        };
        let Some(sym) = fresh(ws, path).and_then(|o| o.find(&sym_path)) else {
            return;
        };
        let range = member_span(&text, sym);
        let (kind, name) = (sym.kind, sym.name.clone());
        ws.set_visible_lines(path, Some(range.clone()), window, cx);
        self.remember(ws, path, Some(sym_path), cx);
        let p = path.to_path_buf();
        let diag = ws
            .document(path)
            .map(|d| cx.observe(d.editor(), move |ws, _, cx| refresh_errors(ws, &p, cx)));
        self.entries.insert(
            path.to_path_buf(),
            Entry {
                kind,
                name,
                range,
                outside: std::mem::take(&mut self.carry),
                errors: 0,
                _diag: diag,
            },
        );
        self.banner(ws, path, cx);
    }

    fn unfocus(
        &mut self,
        ws: &mut Workspace,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) {
        if self.entries.remove(path).is_none() {
            return;
        }
        ws.set_visible_lines(path, None, window, cx);
        ws.set_banner(path, None, cx);
        self.remember(ws, path, None, cx);
        if let Some(doc) = ws.document(path) {
            // Scroll back to the caret: the member the user was in.
            doc.editor().update(cx, |s, cx| {
                let at = s.cursor_position();
                s.set_cursor_position(at, window, cx);
            });
        }
    }

    fn apply_pending(
        &mut self,
        ws: &mut Workspace,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) {
        if fresh(ws, path).is_none() {
            return;
        }
        if let Some(sym) = self.pending.remove(path) {
            self.focus(ws, (path, sym), window, cx);
        }
    }

    /// After a re-parse: keep the same member (a rename changes its key), else restore the session.
    fn outline_changed(
        &mut self,
        ws: &mut Workspace,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) {
        if self.pending.contains_key(path) {
            return self.apply_pending(ws, path, window, cx);
        }
        if let Some(e) = self.entries.get(path) {
            let (kind, outside) = (e.kind, e.outside);
            // No match keeps the current range: half-typed code must not move the view.
            if let Some(sym) = retarget(ws, path, kind, cx) {
                self.carry = outside;
                self.focus(ws, (path, sym), window, cx);
            }
            return;
        }
        let key = path.to_string_lossy().into_owned();
        if let Some(sym) = self.remembered.get(&key).cloned() {
            self.focus(ws, (path, sym), window, cx);
            if !self.entries.contains_key(path) {
                self.remember(ws, path, None, cx); // the member is gone
            }
        }
    }

    /// Design 6.3 step 6: the caret left the visible lines, so follow it.
    fn follow(
        &mut self,
        ws: &mut Workspace,
        loc: &Location,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) {
        let Some(e) = self.entries.get(&loc.path) else {
            return;
        };
        let outside = e.outside;
        // By line, not by byte: the caret just after `}` is still on the member's last line.
        let inside = ws
            .visible_lines(&loc.path)
            .is_none_or(|r| loc.line == 0 || r.contains(&loc.line));
        let Some(outline) = fresh(ws, &loc.path).filter(|_| !inside) else {
            return;
        };
        let member = loc
            .symbol
            .as_ref()
            .filter(|p| outline.find(p).is_some_and(|s| !is_type(s.kind)))
            .cloned();
        match member {
            Some(sym) => {
                self.carry = outside;
                self.focus(ws, (&loc.path, sym), window, cx);
            }
            // One line past the end (Enter or an arrow after the closing `}`): grow, keep focus.
            None => match ws.visible_lines(&loc.path) {
                Some(r) if loc.line == r.end().saturating_add(1) => {
                    let grown = *r.start()..=loc.line;
                    if let Some(e) = self.entries.get_mut(&loc.path) {
                        e.range = grown.clone();
                    }
                    ws.set_visible_lines(&loc.path, Some(grown), window, cx);
                    self.banner(ws, &loc.path, cx);
                }
                _ => self.unfocus(ws, &loc.path, window, cx),
            },
        }
    }

    /// Count edited lines outside the visible range (banner "+K lines changed outside").
    fn edited(
        &mut self,
        ws: &mut Workspace,
        id: &Path,
        lines: &Arc<[LineEdit]>,
        cx: &mut Context<Workspace>,
    ) {
        let Some(e) = self.entries.get_mut(id) else {
            return;
        };
        let mut range = e.range.clone();
        for l in lines.iter() {
            if outside(&range, l) {
                e.outside += l.removed.max(l.inserted);
            }
            range = map_lines(range, &[*l]);
        }
        e.range = range;
        self.banner(ws, id, cx);
    }

    fn banner(&mut self, ws: &mut Workspace, path: &Path, cx: &mut Context<Workspace>) {
        let (Some(e), Some(r), Some(doc)) = (
            self.entries.get_mut(path),
            ws.visible_lines(path),
            ws.document(path),
        ) else {
            return;
        };
        let total = u32::try_from(doc.editor().read(cx).text().lines_len()).unwrap_or(u32::MAX);
        let shown = r.end().saturating_sub(*r.start()) + 1 + u32::from(*r.start() > 0);
        let hidden = total.saturating_sub(shown);
        let mut text = hidden.to_string();
        let mut tooltip = format!("{hidden} lines hidden");
        if e.outside > 0 {
            write!(text, " \u{00B7} +{}", e.outside).ok();
            write!(tooltip, " \u{00B7} +{} lines changed outside", e.outside).ok();
        }
        let errors = hidden_errors(ws, path, &r, cx);
        e.errors = errors;
        if errors > 0 {
            write!(text, " \u{00B7} \u{26A0} {errors}").ok();
            write!(tooltip, " \u{00B7} {errors} hidden errors").ok();
        }
        let p = path.to_path_buf();
        let show: BannerAction = Rc::new(move |window, cx| {
            with_state(window, cx, |st, ws, window, cx| {
                st.unfocus(ws, &p, window, cx);
            });
        });
        let p = path.to_path_buf();
        // The whole file, hidden lines too: no need to leave the focus for Ctrl+A, Ctrl+C.
        let copy: BannerAction = Rc::new(move |_, cx| {
            if let Some(text) = Workspace::global(cx).read(cx).text(&p, cx) {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
            }
        });
        let banner = Banner {
            icon: "icons/eye-off.svg",
            text: SharedString::from(text),
            tooltip: SharedString::from(tooltip),
            actions: vec![
                ("Show file".into(), "icons/eye.svg", show),
                ("Copy file".into(), "icons/copy.svg", copy),
            ],
        };
        ws.set_banner(path, Some(banner), cx);
    }

    fn remember(
        &mut self,
        ws: &mut Workspace,
        path: &Path,
        sym: Option<SymbolPath>,
        cx: &mut Context<Workspace>,
    ) {
        let key = path.to_string_lossy().into_owned();
        match sym {
            Some(s) => self.remembered.insert(key, s),
            None => self.remembered.remove(&key),
        };
        let value = serde_json::to_value(&self.remembered).unwrap_or_default();
        ws.set_extra_session("focus", value, cx);
    }
}
