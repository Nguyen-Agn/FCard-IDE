//! Outline service (design 5.2 `StructureProvider`, 7.2): background parse, debounce, stale drop.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use fcard_logic::outline::{Outline, SymbolPath, TypeView};
use gpui_kit::{
    App, AppContext as _, Context, Entity, Task, Window, component::input::EditorState,
};

use crate::{
    contracts::{Location, Source, StructureProvider, TaskSpec, WorkspaceEvent},
    editor::Banner,
    workspace::Workspace,
};

/// Path of the innermost non-type symbol whose lines contain `line`.
fn member_path(outline: &Outline, line: u32) -> Option<SymbolPath> {
    let (mut level, mut path, mut found) = (&outline.symbols, Vec::new(), None);
    while let Some(s) = level.iter().find(|s| s.lines.contains(&line)) {
        path.push(s.key.clone());
        if !s.kind.is_type() {
            found = Some(path.clone());
        }
        level = &s.children;
    }
    found
}

impl Workspace {
    fn provider_for(&self, path: &Path) -> Option<Arc<dyn StructureProvider>> {
        self.providers.iter().find(|p| p.handles(path)).cloned()
    }

    /// The latest parsed outline of `path` (may lag the buffer by the 150 ms debounce).
    pub fn outline(&self, path: &Path) -> Option<&Outline> {
        self.document(path)?.outline.as_ref()
    }

    /// The buffer text right now.
    pub fn text(&self, path: &Path, cx: &App) -> Option<String> {
        self.document(path)
            .filter(|d| d.is_ready())
            .map(|d| d.text(cx))
    }

    /// Type view of the type containing `byte`; `None` without a provider or outline.
    pub fn type_view_at(&self, path: &Path, byte: usize, cx: &App) -> Option<TypeView> {
        let provider = self.provider_for(path)?;
        let outline = self.outline(path)?;
        // Empty path: no enclosing type; a language may list the file's free functions.
        let sym_path = outline.type_at(byte).map_or_default(|(p, _)| p);
        provider.type_view(&self.text(path, cx)?, outline, &sym_path)
    }

    /// Whether a structure provider handles `path`.
    pub fn has_structure(&self, path: &Path) -> bool {
        self.provider_for(path).is_some()
    }

    /// Type view of the first type in `path`: the buffer when open, else the file (background).
    pub fn file_type_view(&self, path: &Path, cx: &App) -> Task<Option<TypeView>> {
        let Some(provider) = self.provider_for(path) else {
            return Task::ready(None);
        };
        let (text, path) = (self.text(path, cx), path.to_path_buf());
        cx.background_spawn(async move {
            let text = match text {
                Some(t) => t,
                None => fcard_io::fs::load(&path).ok()?.text,
            };
            let outline = provider.outline(&text, 0);
            let first = outline.symbols.iter().find(|s| s.kind.is_type())?;
            provider.type_view(&text, &outline, std::slice::from_ref(&first.key))
        })
    }

    /// Path of the innermost member (not a type) whose lines contain `line`: the buffer when
    /// open, else the file (background). `None` without a provider or outside every member.
    pub fn member_at(&self, path: &Path, line: u32, cx: &App) -> Task<Option<SymbolPath>> {
        let Some(provider) = self.provider_for(path) else {
            return Task::ready(None);
        };
        let (text, path) = (self.text(path, cx), path.to_path_buf());
        cx.background_spawn(async move {
            let text = match text {
                Some(t) => t,
                None => fcard_io::fs::load(&path).ok()?.text,
            };
            member_path(&provider.outline(&text, 0), line)
        })
    }

    /// The language's run command for `path` (background); `None` without provider or outline.
    pub fn run_spec(&self, path: &Path, cx: &App) -> Task<Option<TaskSpec>> {
        self.spec_task(path, None, cx)
    }

    /// The language's command running the test `symbol` in `path` (background).
    pub fn test_spec(&self, path: &Path, symbol: SymbolPath, cx: &App) -> Task<Option<TaskSpec>> {
        self.spec_task(path, Some(symbol), cx)
    }

    fn spec_task(
        &self,
        path: &Path,
        symbol: Option<SymbolPath>,
        cx: &App,
    ) -> Task<Option<TaskSpec>> {
        let (Some(provider), Some(outline), Some(root), Some(text)) = (
            self.provider_for(path),
            self.outline(path).cloned(),
            self.root(),
            self.text(path, cx),
        ) else {
            return Task::ready(None);
        };
        let (root, path) = (root.to_path_buf(), path.to_path_buf());
        cx.background_spawn(async move {
            let src = Source {
                path: &path,
                text: &text,
                outline: &outline,
            };
            match symbol {
                Some(s) => provider.test_spec(&root, &src, &s),
                None => provider.run_spec(&root, &src),
            }
        })
    }

    /// Open `path` at `symbol`; emits `LocationChanged` with the symbol for the focus extra.
    pub fn open_symbol(
        &mut self,
        path: PathBuf,
        symbol: SymbolPath,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let line = self
            .outline(&path)
            .and_then(|o| o.find(&symbol))
            .map_or(0, |s| *s.lines.start());
        let loc = Location {
            path,
            line,
            symbol: Some(symbol),
        };
        self.open_location(&loc, true, window, cx);
        self.emit(WorkspaceEvent::SymbolOpened(loc), window, cx);
    }

    /// Parse again after `delay` (later calls replace earlier ones).
    pub(crate) fn schedule_outline(
        &mut self,
        path: &Path,
        delay: Duration,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(provider) = self.provider_for(path) else {
            return;
        };
        let id = path.to_path_buf();
        let Some(doc) = self.docs.iter_mut().find(|d| d.path == id) else {
            return;
        };
        doc.outline_task = Some(cx.spawn_in(window, async move |this, cx| {
            if !delay.is_zero() {
                cx.background_executor().timer(delay).await;
            }
            let Ok(Some((version, text))) = this.update(cx, |ws, cx| {
                ws.document(&id).map(|d| (d.version, d.text(cx)))
            }) else {
                return;
            };
            let outline = cx
                .background_executor()
                .spawn(async move { provider.outline(&text, version) })
                .await;
            this.update_in(cx, |ws, window, cx| {
                ws.outline_ready(&id, outline, window, cx);
            })
            .ok();
        }));
    }

    fn outline_ready(
        &mut self,
        path: &Path,
        outline: Outline,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(doc) = self.docs.iter_mut().find(|d| d.path == path) else {
            return;
        };
        if doc.version != outline.version {
            return; // stale: a newer parse is scheduled
        }
        doc.outline = Some(outline);
        let editor = doc.state.clone();
        self.emit(
            WorkspaceEvent::OutlineChanged(path.to_path_buf()),
            window,
            cx,
        );
        self.cursor_moved(&editor, window, cx);
        cx.notify();
    }

    /// Announce the innermost symbol under the cursor when it changes (not per keystroke).
    pub(crate) fn cursor_moved(
        &mut self,
        editor: &Entity<EditorState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let active = self.active;
        let Some((ix, doc)) = self
            .docs
            .iter_mut()
            .enumerate()
            .find(|(_, d)| d.state == *editor)
        else {
            return;
        };
        let Some(outline) = doc.outline.as_ref().filter(|o| o.version == doc.version) else {
            return;
        };
        let state = doc.state.read(cx);
        let symbol = outline.at(state.cursor()).map(|(p, _)| p);
        // Also report a caret that left the focused lines within the same symbol.
        let line = state.cursor_position().line;
        let left = doc
            .visible
            .as_ref()
            .is_some_and(|r| line != 0 && !r.contains(&line));
        if (symbol == doc.symbol && !left) || active != Some(ix) {
            return;
        }
        let loc = Location {
            path: doc.path.clone(),
            line: state.cursor_position().line,
            symbol: symbol.clone(),
        };
        doc.symbol = symbol;
        self.emit(WorkspaceEvent::LocationChanged(loc), window, cx);
    }

    /// Show (or clear) a strip above the editor of `path`.
    pub fn set_banner(&mut self, path: &Path, banner: Option<Banner>, cx: &mut Context<Self>) {
        if let Some(doc) = self.docs.iter_mut().find(|d| d.path == path) {
            doc.banner = banner;
            cx.notify();
        }
    }
}
