//! Documents: open, edit, save, close (design 5.1, 6.4, 6.5).

use std::{
    ops::RangeInclusive,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use fcard_io::{
    backup,
    fs::{self, FileStamp, LoadError, Loaded, SaveError},
};
use fcard_logic::{
    focus::LineEdit,
    outline::{Outline, SymbolPath},
    pos,
    text::TextFormat,
};
use gpui_kit::{
    App, AppContext as _, Context, Entity, Subscription, Task, Window,
    component::input::{EditorState, InputEditsEvent, Position, RopeExt as _},
};

use crate::{
    contracts::{Location, TextChange, WorkspaceEvent},
    editor::Banner,
    folding::clamp_scroll,
    notify::{Choice, Level, ask, notify},
    workspace::Workspace,
};

/// Read-only text with no file behind it, for `Workspace::open_virtual`.
pub struct VirtualDoc {
    /// Identity: reopening the same key reuses the tab.
    pub key: PathBuf,
    /// Tab label; its extension picks the syntax.
    pub title: String,
    pub text: String,
    pub line: u32,
}

/// What a file read produced (stamp is `None` for a file that only exists as an emergency copy).
#[derive(Default)]
pub(crate) struct Content {
    pub text: String,
    pub format: TextFormat,
    pub stamp: Option<FileStamp>,
}

impl From<Loaded> for Content {
    fn from(l: Loaded) -> Self {
        Self {
            text: l.text,
            format: l.format,
            stamp: Some(l.stamp),
        }
    }
}

pub(crate) enum Phase {
    Unloaded,
    Loading,
    Ready,
}

/// How the file on disk relates to the buffer.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Disk {
    InSync,
    /// Changed by someone else while the buffer has edits.
    Changed,
    Deleted,
}

pub struct Document {
    pub path: PathBuf,
    pub(crate) state: Entity<EditorState>,
    pub(crate) phase: Phase,
    pub version: u64,
    pub(crate) saved: u64,
    pub(crate) format: TextFormat,
    pub(crate) stamp: Option<FileStamp>,
    pub(crate) disk: Disk,
    pub(crate) backup: Option<Task<()>>,
    pub(crate) goto: Option<u32>,
    /// False when opened as a preview: focus stays where it is (e.g. the tree).
    pub(crate) focus: bool,
    pub(crate) restore: Option<String>,
    pub(crate) outline: Option<Outline>,
    pub(crate) outline_task: Option<Task<()>>,
    /// Innermost symbol under the cursor, as last announced.
    pub(crate) symbol: Option<SymbolPath>,
    pub(crate) goto_symbol: Option<SymbolPath>,
    /// Desired visible lines (function focus); `None` shows everything.
    pub(crate) visible: Option<RangeInclusive<u32>>,
    pub(crate) fold_task: Option<Task<()>>,
    pub(crate) banner: Option<Banner>,
    /// Read-only text with no file behind it (`path` is only a key): never saved, watched or announced.
    pub(crate) virtual_doc: bool,
    /// Tab label for a virtual document.
    pub(crate) title: Option<String>,
    /// Ends the current undo step after a pause in typing.
    pub(crate) undo_pause: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

impl Document {
    pub fn is_dirty(&self) -> bool {
        !self.virtual_doc && self.version != self.saved
    }

    pub fn editor(&self) -> &Entity<EditorState> {
        &self.state
    }

    pub fn is_ready(&self) -> bool {
        matches!(self.phase, Phase::Ready)
    }

    pub fn name(&self) -> String {
        if let Some(t) = &self.title {
            return t.clone();
        }
        self.path.file_name().map_or_else(
            || self.path.display().to_string(),
            |n| n.to_string_lossy().into_owned(),
        )
    }

    pub fn text(&self, cx: &gpui_kit::App) -> String {
        self.state.read(cx).value().to_string()
    }
}

/// What to do once a save has succeeded.
#[derive(Clone)]
pub(crate) enum After {
    Nothing,
    Close,
    Continue(Cont),
}

/// What waits for all documents to be clean.
#[derive(Clone)]
pub(crate) enum Cont {
    Quit,
    OpenProject(PathBuf),
}

#[derive(Clone)]
pub(crate) struct SaveOpts {
    pub force: bool,
    pub auto: bool,
    pub after: After,
}

impl Workspace {
    pub fn document(&self, path: &Path) -> Option<&Document> {
        self.docs.iter().find(|d| d.path == path)
    }

    /// The banner shown above `path`, if any.
    pub fn banner(&self, path: &Path) -> Option<&Banner> {
        self.document(path)?.banner.as_ref()
    }

    /// Open documents, in tab order.
    pub fn documents(&self) -> &[Document] {
        &self.docs
    }

    pub fn active_document(&self) -> Option<&Document> {
        self.active.and_then(|ix| self.docs.get(ix))
    }

    pub(crate) fn index_of(&self, path: &Path) -> Option<usize> {
        self.docs.iter().position(|d| d.path == path)
    }

    pub(crate) fn any_dirty(&self) -> bool {
        self.docs.iter().any(Document::is_dirty)
    }

    /// Open `loc.path` in a tab (loading it if needed) and record it in history.
    pub fn open_location(
        &mut self,
        loc: &Location,
        record: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ix = match self.index_of(&loc.path) {
            Some(ix) => ix,
            None => self.add_doc(loc.path.clone(), window, cx),
        };
        if let Some(doc) = self.docs.get_mut(ix) {
            doc.goto = (loc.line > 0).then_some(loc.line);
            doc.goto_symbol.clone_from(&loc.symbol);
            doc.focus = true;
        }
        self.activate(ix, record, window, cx);
    }

    /// Open `path` like `open_path` but leave keyboard focus where it is.
    pub fn preview_path(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let loc = Location::line(path, 0);
        let ix = match self.index_of(&loc.path) {
            Some(ix) => ix,
            None => self.add_doc(loc.path.clone(), window, cx),
        };
        if let Some(doc) = self.docs.get_mut(ix) {
            doc.goto = None;
            doc.focus = false;
        }
        self.activate(ix, true, window, cx);
    }

    /// A file or folder was renamed on disk: open documents under `from` follow it to `to`.
    pub fn path_renamed(
        &mut self,
        from: &Path,
        to: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let moved: Vec<(PathBuf, PathBuf)> = self
            .docs
            .iter()
            .filter_map(|d| {
                let rest = d.path.strip_prefix(from).ok()?;
                let new = if rest.as_os_str().is_empty() {
                    to.to_path_buf()
                } else {
                    to.join(rest)
                };
                Some((d.path.clone(), new))
            })
            .collect();
        for (old, new) in moved {
            self.drop_backup(&old, cx);
            if let Some(d) = self.docs.iter_mut().find(|d| d.path == old) {
                d.path.clone_from(&new);
            }
            self.schedule_backup(&new, cx);
            self.emit(WorkspaceEvent::DocumentClosed(old), window, cx);
            self.emit(WorkspaceEvent::DocumentOpened(new), window, cx);
        }
        self.schedule_session(cx);
        cx.notify();
    }

    pub fn open_path(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.open_location(&Location::line(path, 0), true, window, cx);
    }

    /// Create an unloaded tab. The language name is the file extension (data, not a list).
    pub(crate) fn add_doc(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> usize {
        let language = ext_of(&path);
        self.add_doc_as(path, language, window, cx)
    }

    fn add_doc_as(
        &mut self,
        path: PathBuf,
        language: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> usize {
        let tab = self.tab_size();
        let state = cx.new(|cx| {
            EditorState::new(window, cx)
                .language(language)
                .tab_size(tab)
        });
        // Look the path up by editor: a rename changes it.
        let edits = cx.subscribe_in(
            &state,
            window,
            move |ws, editor, ev: &InputEditsEvent, window, cx| {
                let id = ws.docs.iter().find(|d| d.state == *editor);
                if let Some(id) = id.map(|d| d.path.clone()) {
                    ws.edited(&id, ev, window, cx);
                }
            },
        );
        let repaint = cx.observe_in(&state, window, |ws, editor, window, cx| {
            ws.cursor_moved(&editor, window, cx);
            ws.keep_folds(&editor, cx);
            // Not now: the new offset is only applied by a paint, so clamping from the
            // observer it notifies would call itself forever.
            if ws
                .docs
                .iter()
                .any(|d| d.state == editor && d.visible.is_some())
            {
                window.on_next_frame(move |_, cx| clamp_scroll(&editor, cx));
            }
            cx.notify();
        });
        self.docs.push(Document {
            path,
            state,
            phase: Phase::Unloaded,
            version: 0,
            saved: 0,
            format: TextFormat::default(),
            stamp: None,
            disk: Disk::InSync,
            backup: None,
            goto: None,
            focus: true,
            restore: None,
            outline: None,
            outline_task: None,
            symbol: None,
            goto_symbol: None,
            visible: None,
            fold_task: None,
            banner: None,
            virtual_doc: false,
            title: None,
            undo_pause: None,
            _subs: vec![edits, repaint],
        });
        self.docs.len() - 1
    }

    /// Open read-only `text` in a tab keyed by `key` (an existing tab with that key is reused and
    /// moved to `line`). The tab is titled `title`; its syntax comes from the title's extension.
    /// Never saved, backed up, watched, stored in the session or announced to extras.
    pub fn open_virtual(&mut self, doc: VirtualDoc, window: &mut Window, cx: &mut Context<Self>) {
        let VirtualDoc {
            key,
            title,
            text,
            line,
        } = doc;
        let ix = if let Some(ix) = self.index_of(&key) {
            ix
        } else {
            let ix = self.add_doc_as(key, ext_of(Path::new(&title)), window, cx);
            if let Some(d) = self.docs.get_mut(ix) {
                d.virtual_doc = true;
                d.title = Some(title);
            }
            let content = Content {
                text,
                ..Content::default()
            };
            self.fill(ix, content, window, cx);
            ix
        };
        if let Some(doc) = self.docs.get_mut(ix) {
            doc.goto = (line > 0).then_some(line);
            doc.focus = true;
        }
        self.activate(ix, true, window, cx);
    }

    /// Switch to tab `ix`: autosave the old one, load the new one when needed.
    pub(crate) fn activate(
        &mut self,
        ix: usize,
        record: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.active.is_some_and(|old| old != ix) {
            self.autosave_active(window, cx);
        }
        self.hide_extensions();
        let Some(doc) = self.docs.get_mut(ix) else {
            return;
        };
        self.active = Some(ix);
        self.extra_tab_shown = false;
        let symbol = doc.goto_symbol.take();
        doc.symbol.clone_from(&symbol);
        let loc = Location {
            path: doc.path.clone(),
            line: doc.goto.unwrap_or(0),
            symbol,
        };
        if record {
            self.history.push(loc.clone());
        }
        if doc.is_ready() {
            self.apply_goto(ix, window, cx);
        } else {
            self.ensure_loaded(ix, window, cx);
        }
        self.emit(WorkspaceEvent::LocationChanged(loc), window, cx);
        self.schedule_session(cx);
        cx.notify();
    }

    fn apply_goto(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(doc) = self.docs.get_mut(ix) else {
            return;
        };
        let line = doc.goto.take();
        let focus = std::mem::replace(&mut doc.focus, true);
        doc.state.update(cx, |s, cx| match line {
            // Past the indentation: column 0 is outside a declaration, and the cursor move
            // would report the enclosing class instead of the symbol just opened.
            Some(l) => {
                let line = s
                    .text()
                    .slice_line(usize::try_from(l).unwrap_or(usize::MAX));
                let col = pos::first_non_blank(&line.to_string());
                s.set_cursor_position(Position::new(l, col), window, cx);
            }
            None if focus => s.focus(window, cx),
            None => {}
        });
    }

    fn ensure_loaded(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(doc) = self.docs.get_mut(ix) else {
            return;
        };
        if !matches!(doc.phase, Phase::Unloaded) {
            return;
        }
        doc.phase = Phase::Loading;
        let path = doc.path.clone();
        let read = path.clone();
        let task = cx.background_spawn(async move { fs::load(&read) });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            this.update_in(cx, |ws, window, cx| ws.loaded(&path, result, window, cx))
                .ok();
        })
        .detach();
    }

    fn loaded(
        &mut self,
        path: &Path,
        result: Result<Loaded, LoadError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ix) = self.index_of(path) else {
            return;
        };
        let missing_with_backup = matches!(&result, Err(LoadError::Io(e)) if e.kind() == std::io::ErrorKind::NotFound)
            && self.docs.get(ix).is_some_and(|d| d.restore.is_some());
        match result {
            Ok(l) => self.fill(ix, Content::from(l), window, cx),
            Err(_) if missing_with_backup => {
                self.fill(ix, Content::default(), window, cx);
                if let Some(d) = self.docs.get_mut(ix) {
                    d.disk = Disk::Deleted;
                }
            }
            Err(e) => {
                // D7: binary, too large or unreadable files get no tab.
                let name = path.display();
                notify(window, cx, Level::Error, format!("Cannot open {name}: {e}"));
                self.remove_doc(ix, window, cx);
            }
        }
    }

    fn fill(&mut self, ix: usize, content: Content, window: &mut Window, cx: &mut Context<Self>) {
        let Some(doc) = self.docs.get_mut(ix) else {
            return;
        };
        doc.state
            .update(cx, |s, cx| s.set_value(content.text, window, cx));
        doc.phase = Phase::Ready;
        doc.format = content.format;
        doc.stamp = content.stamp;
        let path = doc.path.clone();
        if let Some(backup) = doc.restore.take() {
            doc.state
                .update(cx, |s, cx| s.set_value(backup, window, cx));
            doc.version += 1;
            self.schedule_backup(&path, cx);
        }
        if self.active == Some(ix) {
            self.apply_goto(ix, window, cx);
        }
        log::info!("perf doc_ready_ms={}", self.start_elapsed_ms());
        self.schedule_outline(&path, Duration::ZERO, window, cx);
        self.refold(&path, window, cx);
        if !self.document(&path).is_some_and(|d| d.virtual_doc) {
            self.emit(WorkspaceEvent::DocumentOpened(path), window, cx);
        }
        cx.notify();
    }

    fn edited(
        &mut self,
        id: &Path,
        ev: &InputEditsEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(doc) = self.docs.iter_mut().find(|d| d.path == id) else {
            return;
        };
        doc.version += 1;
        let version = doc.version;
        let changes: Arc<[TextChange]> = ev
            .edits()
            .iter()
            .map(|(e, _)| TextChange {
                start_byte: e.start_byte,
                old_end_byte: e.old_end_byte,
                new_end_byte: e.new_end_byte,
            })
            .collect();
        let lines = line_edits(ev);
        self.undo_steps(id, ev, window, cx);
        self.schedule_backup(id, cx);
        self.schedule_outline(id, OUTLINE_DEBOUNCE, window, cx);
        self.map_visible(id, &lines, window, cx);
        self.emit(
            WorkspaceEvent::DocumentEdited {
                id: id.to_path_buf(),
                version,
                changes,
                lines,
            },
            window,
            cx,
        );
        cx.notify();
    }

    /// One undo step per word or typing pause: the editor merges a whole typing run into one.
    /// The step ends after an inserted non-word character, or after `UNDO_PAUSE` without edits.
    fn undo_steps(
        &mut self,
        id: &Path,
        ev: &InputEditsEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(doc) = self.docs.iter_mut().find(|d| d.path == id) else {
            return;
        };
        let editor = doc.state.clone();
        let ends_word = match ev.edits() {
            [(e, _)] if e.new_end_byte > e.start_byte => {
                let text = editor.read(cx).text();
                let last = text
                    .try_slice(e.start_byte..e.new_end_byte)
                    .ok()
                    .and_then(|t| t.chars().last());
                last.is_some_and(|c| !(c.is_alphanumeric() || c == '_'))
            }
            _ => false,
        };
        if ends_word {
            end_undo_step(&editor, window, cx);
        }
        doc.undo_pause = Some(cx.spawn_in(window, async move |_, cx| {
            cx.background_executor().timer(UNDO_PAUSE).await;
            cx.update(|window, cx| end_undo_step(&editor, window, cx))
                .ok();
        }));
    }

    /// Delete the emergency copy of `path` (after save, discard or close).
    fn drop_backup(&self, path: &Path, cx: &mut Context<Self>) {
        if self.persist {
            let p = path.to_path_buf();
            cx.background_spawn(async move { backup::remove(&p).ok() })
                .detach();
        }
    }

    /// Emergency copy of a dirty buffer after 2 s without typing (D3).
    pub(crate) fn schedule_backup(&mut self, path: &Path, cx: &mut Context<Self>) {
        if !self.persist {
            return;
        }
        let id = path.to_path_buf();
        let Some(doc) = self.docs.iter_mut().find(|d| d.path == id) else {
            return;
        };
        doc.backup = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(2)).await;
            let job = this
                .update(cx, |ws, cx| ws.dirty_text(&id, cx))
                .ok()
                .flatten();
            let Some((path, text)) = job else {
                return;
            };
            cx.background_spawn(async move { write_backup(&path, &text) })
                .await;
        }));
    }

    fn dirty_text(&self, path: &Path, cx: &gpui_kit::App) -> Option<(PathBuf, String)> {
        let doc = self.document(path).filter(|d| d.is_dirty())?;
        Some((path.to_path_buf(), doc.text(cx)))
    }

    pub fn save_active(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(path) = self.active_document().map(|d| d.path.clone()) {
            let opts = SaveOpts {
                force: false,
                auto: false,
                after: After::Nothing,
            };
            self.save(path, opts, window, cx);
        }
    }

    pub(crate) fn autosave_active(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(path) = self.active_document().map(|d| d.path.clone()) {
            self.autosave(path, window, cx);
        }
    }

    pub(crate) fn autosave_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths: Vec<_> = self.docs.iter().map(|d| d.path.clone()).collect();
        for path in paths {
            self.autosave(path, window, cx);
        }
    }

    fn autosave(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let dirty = self
            .document(&path)
            .is_some_and(|d| d.is_dirty() && d.is_ready());
        if self.settings.editor.autosave && dirty {
            let opts = SaveOpts {
                force: false,
                auto: true,
                after: After::Nothing,
            };
            self.save(path, opts, window, cx);
        }
    }

    /// Atomic save on the background executor (design 6.4).
    pub(crate) fn save(
        &mut self,
        path: PathBuf,
        opts: SaveOpts,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(doc) = self
            .document(&path)
            .filter(|d| d.is_ready() && !d.virtual_doc)
        else {
            return;
        };
        let text = doc.text(cx);
        let (format, version) = (doc.format, doc.version);
        let expected = if opts.force || doc.disk == Disk::Deleted {
            None
        } else {
            doc.stamp
        };
        let target = path.clone();
        let task = cx.background_spawn(async move { fs::save(&target, &text, format, expected) });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let done = SaveDone {
                path,
                version,
                opts,
                result,
            };
            this.update_in(cx, |ws, window, cx| ws.saved(done, window, cx))
                .ok();
        })
        .detach();
    }

    fn saved(&mut self, done: SaveDone, window: &mut Window, cx: &mut Context<Self>) {
        let SaveDone {
            path,
            version,
            opts,
            result,
        } = done;
        let Some(doc) = self.docs.iter_mut().find(|d| d.path == path) else {
            return;
        };
        match result {
            Ok(stamp) => {
                doc.stamp = Some(stamp);
                doc.saved = version;
                doc.disk = Disk::InSync;
                doc.backup = None;
                self.drop_backup(&path, cx);
                self.emit(WorkspaceEvent::DocumentSaved(path.clone()), window, cx);
                self.after_save(&path, &opts.after, window, cx);
                cx.notify();
            }
            Err(SaveError::ChangedOnDisk) if opts.auto => {
                doc.disk = Disk::Changed;
                cx.notify();
            }
            Err(SaveError::ChangedOnDisk) => Self::ask_overwrite(&path, &opts, window, cx),
            Err(e) => {
                let name = path.display();
                let text = format!(
                    "Cannot save {name}: {e}. Your changes are still open and backed up; fix the problem and save again."
                );
                notify(window, cx, Level::Error, text);
            }
        }
    }

    fn after_save(
        &mut self,
        path: &Path,
        after: &After,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match after {
            After::Close => self.close_now(path, window, cx),
            After::Continue(c) if !self.any_dirty() => self.run_cont(c.clone(), window, cx),
            After::Nothing | After::Continue(_) => {}
        }
    }

    /// D2: the file changed behind our back; ask before overwriting.
    fn ask_overwrite(path: &Path, opts: &SaveOpts, window: &mut Window, cx: &mut Context<Self>) {
        let ws = cx.weak_entity();
        let (p1, p2, opts) = (path.to_path_buf(), path.to_path_buf(), opts.clone());
        let choices = vec![
            Choice::act("Overwrite", &ws, move |ws, window, cx| {
                let forced = SaveOpts {
                    force: true,
                    ..opts.clone()
                };
                ws.save(p1.clone(), forced, window, cx);
            }),
            Choice::act("Reload", &ws, move |_, window, cx| {
                Workspace::reload(&p2, window, cx);
            }),
            Choice::dismiss("Cancel"),
        ];
        let body = format!(
            "{} was changed on disk since you opened it.",
            path.display()
        );
        ask(window, cx, "File changed on disk".into(), body, choices);
    }

    /// Show the extra's center tab (or go back to the active document); no-op without one.
    pub fn show_extra_tab(&mut self, show: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.extra_tab.is_none() || self.extra_tab_shown == show {
            return;
        }
        self.extra_tab_shown = show;
        if show {
            self.hide_extensions();
            self.autosave_active(window, cx);
        } else if let Some(doc) = self.active_document() {
            doc.state.update(cx, |s, cx| s.focus(window, cx));
        }
        cx.notify();
    }

    pub fn extra_tab_shown(&self) -> bool {
        self.extra_tab_shown
    }

    pub fn close_active(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.extensions_shown() {
            self.close_extensions(window, cx);
        } else if self.extra_tab_shown {
            self.show_extra_tab(false, window, cx);
        } else if let Some(path) = self.active_document().map(|d| d.path.clone()) {
            self.close_tab(&path, window, cx);
        }
    }

    /// Switch to the neighbouring tab, wrapping around.
    pub(crate) fn cycle_tab(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let n = self.docs.len();
        if let Some(ix) = self.active.filter(|_| n > 1) {
            let step = if forward { 1 } else { n - 1 };
            self.activate((ix + step) % n, true, window, cx);
        }
    }

    pub(crate) fn reopen_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        while let Some(path) = self.closed.pop() {
            if self.index_of(&path).is_none() {
                self.open_path(path, window, cx);
                return;
            }
        }
    }

    pub(crate) fn save_dirty(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dirty: Vec<_> = self
            .docs
            .iter()
            .filter(|d| d.is_dirty() && !d.virtual_doc)
            .map(|d| d.path.clone())
            .collect();
        for path in dirty {
            let opts = SaveOpts {
                force: false,
                auto: false,
                after: After::Nothing,
            };
            self.save(path, opts, window, cx);
        }
    }

    /// D3: a dirty tab asks Save / Discard / Cancel.
    pub fn close_tab(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let Some(doc) = self.document(path) else {
            return;
        };
        if !doc.is_dirty() {
            self.close_now(path, window, cx);
            return;
        }
        let ws = cx.weak_entity();
        let (p1, p2) = (path.to_path_buf(), path.to_path_buf());
        let choices = vec![
            Choice::act("Save", &ws, move |ws, window, cx| {
                let opts = SaveOpts {
                    force: false,
                    auto: false,
                    after: After::Close,
                };
                ws.save(p1.clone(), opts, window, cx);
            }),
            Choice::act("Discard", &ws, move |ws, window, cx| {
                ws.close_now(&p2, window, cx);
            }),
            Choice::dismiss("Cancel"),
        ];
        let body = format!("Save changes to {}?", doc.name());
        ask(window, cx, "Unsaved changes".into(), body, choices);
    }

    pub(crate) fn close_now(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ix) = self.index_of(path) {
            self.remove_doc(ix, window, cx);
        }
    }

    /// Drop the tab (and its emergency copy) and pick a neighbour.
    pub(crate) fn remove_doc(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if ix >= self.docs.len() {
            return;
        }
        let doc = self.docs.remove(ix);
        if !doc.virtual_doc {
            self.closed.push(doc.path.clone());
            self.drop_backup(&doc.path, cx);
            self.emit(WorkspaceEvent::DocumentClosed(doc.path), window, cx);
        }
        self.active = match self.active {
            _ if self.docs.is_empty() => None,
            Some(a) if a == ix => Some(ix.min(self.docs.len() - 1)),
            Some(a) if a > ix => Some(a - 1),
            other => other,
        };
        if let Some(a) = self.active {
            self.activate(a, false, window, cx);
        }
        self.schedule_session(cx);
        cx.notify();
    }

    /// Run `cont` once nothing is dirty; otherwise ask Save / Discard / Cancel.
    pub(crate) fn confirm_dirty(
        &mut self,
        cont: Cont,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.any_dirty() {
            self.run_cont(cont, window, cx);
            return;
        }
        let ws = cx.weak_entity();
        let (c1, c2) = (cont.clone(), cont);
        let choices = vec![
            Choice::act("Save", &ws, move |ws, window, cx| {
                ws.save_all(&c1, window, cx);
            }),
            Choice::act("Discard", &ws, move |ws, window, cx| {
                for d in &mut ws.docs {
                    d.saved = d.version;
                }
                ws.run_cont(c2.clone(), window, cx);
            }),
            Choice::dismiss("Cancel"),
        ];
        let n = self.docs.iter().filter(|d| d.is_dirty()).count();
        let body = format!("{n} file(s) have unsaved changes.");
        ask(window, cx, "Unsaved changes".into(), body, choices);
    }

    fn save_all(&mut self, cont: &Cont, window: &mut Window, cx: &mut Context<Self>) {
        let dirty: Vec<_> = self
            .docs
            .iter()
            .filter(|d| d.is_dirty())
            .map(|d| d.path.clone())
            .collect();
        for path in dirty {
            let opts = SaveOpts {
                force: false,
                auto: false,
                after: After::Continue(cont.clone()),
            };
            self.save(path, opts, window, cx);
        }
    }

    pub(crate) fn run_cont(&mut self, cont: Cont, window: &mut Window, cx: &mut Context<Self>) {
        match cont {
            Cont::Quit => {
                self.emit(WorkspaceEvent::ProjectClosing, window, cx);
                let paths: Vec<_> = self.docs.iter().map(|d| d.path.clone()).collect();
                for p in paths {
                    self.drop_backup(&p, cx);
                }
                cx.quit();
            }
            Cont::OpenProject(root) => self.open_project(root, window, cx),
        }
    }

    /// Window close request: false keeps the window while the dialog is open.
    pub(crate) fn should_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.any_dirty() {
            self.confirm_dirty(Cont::Quit, window, cx);
            return false;
        }
        self.emit(WorkspaceEvent::ProjectClosing, window, cx);
        true
    }
}

pub(crate) struct SaveDone {
    path: PathBuf,
    version: u64,
    opts: SaveOpts,
    result: Result<FileStamp, SaveError>,
}

const OUTLINE_DEBOUNCE: Duration = Duration::from_millis(150);
const UNDO_PAUSE: Duration = Duration::from_secs(1);

/// The next edit starts a new undo step. `unselect` is the editor's only public way to say so;
/// with nothing selected it leaves the cursor where it is.
fn end_undo_step(editor: &Entity<EditorState>, window: &mut Window, cx: &mut App) {
    editor.update(cx, |s, cx| {
        if s.selected_range().is_empty() {
            s.unselect(window, cx);
        }
    });
}

fn row(r: usize) -> u32 {
    u32::try_from(r).unwrap_or(u32::MAX)
}

/// Edits in lines: only newline count changes matter; an edit starting at column 0 inserts
/// before its first line, any other edit changes the lines after its first one.
fn line_edits(ev: &InputEditsEvent) -> Arc<[LineEdit]> {
    ev.edits()
        .iter()
        .filter_map(|(e, _)| {
            let first = e.start_position.row;
            let removed = row(e.old_end_position.row.saturating_sub(first));
            let inserted = row(e.new_end_position.row.saturating_sub(first));
            (removed != 0 || inserted != 0).then(|| LineEdit {
                start: row(first) + u32::from(e.start_position.column > 0),
                removed,
                inserted,
            })
        })
        .collect()
}

fn write_backup(path: &Path, text: &str) {
    if let Err(e) = backup::write(path, text) {
        log::warn!("backup of {} failed: {e}", path.display());
    }
}

/// The highlighter's name for a file: its extension, or the language of one it does not know.
fn ext_of(path: &Path) -> String {
    match path.file_name().and_then(|n| n.to_str()) {
        Some("Makefile" | "makefile" | "GNUmakefile") => return "make".into(),
        Some("CMakeLists.txt") => return "cmake".into(),
        _ => {}
    }
    let ext = path
        .extension()
        .map_or_else(String::new, |e| e.to_string_lossy().into_owned());
    match ext.as_str() {
        "h" => "c",
        "hpp" | "hh" | "cc" | "cxx" => "cpp",
        "htm" => "html",
        "mjs" | "cjs" | "jsx" => "js",
        "mk" => "make",
        "bash" | "zsh" => "bash",
        "patch" => "diff",
        "gql" => "graphql",
        "exs" => "elixir",
        "sc" | "sbt" => "scala",
        _ => return ext,
    }
    .into()
}

#[cfg(test)]
mod language_tests {
    use super::*;

    #[test]
    fn names_for_the_highlighter() {
        for (file, want) in [
            ("a/Makefile", "make"),
            ("CMakeLists.txt", "cmake"),
            ("x.h", "c"),
            ("x.jsx", "js"),
            ("x.toml", "toml"),
            ("LICENSE", ""),
        ] {
            assert_eq!(ext_of(Path::new(file)), want, "{file}");
        }
    }
}
