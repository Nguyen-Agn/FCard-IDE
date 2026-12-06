//! The tree view: model of loaded directories, rows, prompts, operations.

use std::{
    collections::{HashMap, HashSet},
    io,
    path::{Path, PathBuf},
    rc::Rc,
};

use fcard_core::{Highlight, Level, ROW_REM, Workspace, WorkspaceEvent, fade, notify};
use fcard_io::fs::{self, DirEntry};
use gpui_kit::{
    App, AppContext as _, ClipboardItem, Context, Entity, Global, InteractiveElement as _,
    IntoElement, KeyDownEvent, ParentElement as _, Render, SharedString, Styled as _, Subscription,
    Window,
    component::{
        ActiveTheme as _, Icon, h_flex,
        input::{Input, InputEvent, InputState},
        list::ListItem,
        menu::{PopupMenu, PopupMenuItem},
        tree::{TreeEntry, TreeEvent, TreeItem, TreeState, tree},
        v_flex,
    },
    div,
    prelude::*,
    px, rems,
};

use crate::{
    CopyPath, MoveToTrash, NewFile, NewFolder, RenameEntry,
    pure::{self, Guide},
};

/// The one tree view of the app (also how events and tests reach it).
pub struct Handle(pub Entity<TreeView>);
impl Global for Handle {}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Op {
    NewFile,
    NewFolder,
    Rename,
}

/// A create or rename: `target` as in [`Prompt`], `dest` the path to create or rename to.
#[derive(Clone)]
pub struct Job {
    pub op: Op,
    pub target: PathBuf,
    pub dest: PathBuf,
}

impl Job {
    pub fn new(op: Op, target: PathBuf, name: &str) -> Self {
        let base = match op {
            Op::Rename => target.parent().unwrap_or(&target),
            _ => &target,
        };
        let dest = base.join(name);
        Self { op, target, dest }
    }
}

/// Name being typed: for new entries `target` is the parent directory, for rename the entry.
struct Prompt {
    op: Op,
    target: PathBuf,
}

pub struct TreeView {
    root: Option<PathBuf>,
    exclude: Vec<String>,
    dirs: HashMap<PathBuf, Vec<DirEntry>>,
    expanded: HashSet<PathBuf>,
    failed: HashSet<PathBuf>,
    /// Guide lines of every loaded row, by row id; rebuilt with the items.
    guides: Rc<HashMap<SharedString, Vec<Guide>>>,
    pub(crate) state: Entity<TreeState>,
    prompt: Option<Prompt>,
    input: Entity<InputState>,
    ws: Entity<Workspace>,
    _subs: Vec<Subscription>,
}

/// Directory rows carry a trailing `/` in their id; the placeholder of an unloaded one ends in NUL.
fn id_path(id: &str) -> PathBuf {
    PathBuf::from(id.trim_end_matches(['/', '\0']))
}

fn id_of(entry: &DirEntry) -> String {
    let p = entry.path.display();
    if entry.is_dir {
        format!("{p}/")
    } else {
        p.to_string()
    }
}

impl TreeView {
    pub fn new(exclude: Vec<String>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let state = cx.new(|cx| TreeState::new(cx));
        let input = cx.new(|cx| InputState::new(window, cx));
        let ws = Workspace::global(cx);
        let subs = vec![
            cx.observe(&ws, |_, _, cx| cx.notify()),
            cx.subscribe(&state, |v, _, ev: &TreeEvent, cx| v.on_tree_event(ev, cx)),
            cx.subscribe_in(
                &input,
                window,
                |v, _, ev: &InputEvent, window, cx| match ev {
                    InputEvent::PressEnter { .. } => v.confirm(window, cx),
                    // Clicked elsewhere (not another app): the prompt is abandoned, like Esc.
                    InputEvent::Blur if window.is_window_active() => {
                        v.prompt = None;
                        cx.notify();
                    }
                    InputEvent::Blur | InputEvent::Change | InputEvent::Focus => {}
                },
            ),
        ];
        Self {
            root: None,
            exclude,
            dirs: HashMap::new(),
            expanded: HashSet::new(),
            failed: HashSet::new(),
            guides: Rc::default(),
            state,
            prompt: None,
            input,
            ws,
            _subs: subs,
        }
    }

    pub fn on_event(&mut self, ev: &WorkspaceEvent, cx: &mut Context<Self>) {
        match ev {
            WorkspaceEvent::ProjectOpened { root } => {
                self.dirs.clear();
                self.expanded.clear();
                self.failed.clear();
                self.root = Some(root.clone());
                self.load(root.clone(), cx);
            }
            WorkspaceEvent::ProjectClosing => {
                self.root = None;
                self.dirs.clear();
                self.rebuild(cx);
            }
            WorkspaceEvent::FilesChanged(changes) => {
                let dirs = pure::affected_dirs(changes, || self.shown_dirs(), |p| self.is_shown(p));
                for dir in dirs {
                    self.load(dir, cx);
                }
            }
            WorkspaceEvent::SettingsChanged(s) => self.exclude.clone_from(&s.files_exclude),
            _ => {}
        }
    }

    fn is_shown(&self, dir: &Path) -> bool {
        self.root.as_deref() == Some(dir) || self.expanded.contains(dir)
    }

    fn shown_dirs(&self) -> Vec<PathBuf> {
        self.root
            .iter()
            .chain(self.expanded.iter())
            .cloned()
            .collect()
    }

    fn on_tree_event(&mut self, ev: &TreeEvent, cx: &mut Context<Self>) {
        match ev {
            TreeEvent::Expanded(id) => {
                let dir = id_path(id);
                self.expanded.insert(dir.clone());
                self.load(dir, cx);
            }
            TreeEvent::Collapsed(id) => {
                self.expanded.remove(&id_path(id));
            }
        }
    }

    /// Read one directory on the background executor, then rebuild the rows.
    fn load(&mut self, dir: PathBuf, cx: &mut Context<Self>) {
        let (d, exclude) = (dir.clone(), self.exclude.clone());
        let task = cx.background_spawn(async move { fs::list_dir(&d, &exclude) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |v, cx| v.loaded(dir, result, cx)).ok();
        })
        .detach();
    }

    fn loaded(&mut self, dir: PathBuf, result: io::Result<Vec<DirEntry>>, cx: &mut Context<Self>) {
        match result {
            Ok(entries) => {
                self.failed.remove(&dir);
                self.dirs.insert(dir, entries);
            }
            Err(e) => {
                log::warn!("cannot read {}: {e}", dir.display());
                self.dirs.remove(&dir);
                self.failed.insert(dir);
            }
        }
        self.rebuild(cx);
    }

    // shortcut: rebuilds every loaded item on each change; fine until trees of 100k+ loaded rows.
    fn items_of(
        &self,
        dir: &Path,
        prefix: &[Guide],
        guides: &mut HashMap<SharedString, Vec<Guide>>,
    ) -> Vec<TreeItem> {
        let Some(entries) = self.dirs.get(dir) else {
            return Vec::new();
        };
        let top = self.root.as_deref() == Some(dir);
        let count = entries.len();
        entries
            .iter()
            .enumerate()
            .map(|(ix, e)| {
                let (own, child) = pure::guides(prefix, top, ix + 1 == count);
                let item = TreeItem::new(id_of(e), e.name.clone());
                guides.insert(item.id.clone(), own);
                if !e.is_dir {
                    return item;
                }
                let children = if self.dirs.contains_key(&e.path) {
                    self.items_of(&e.path, &child, guides)
                } else if self.failed.contains(&e.path) {
                    Vec::new() // unreadable: shown, not expandable (F8)
                } else {
                    let ph = TreeItem::new(format!("{}\0", e.path.display()), "\u{2026}");
                    vec![ph.disabled(true)]
                };
                item.children(children)
                    .expanded(self.expanded.contains(&e.path))
            })
            .collect()
    }

    fn rebuild(&mut self, cx: &mut Context<Self>) {
        let mut guides = HashMap::new();
        let items = self
            .root
            .as_deref()
            .map_or_default(|r| self.items_of(r, &[], &mut guides));
        self.guides = Rc::new(guides);
        self.state.update(cx, |s, cx| s.set_items(items, cx));
        cx.notify();
    }

    /// Ids of the visible rows (tests).
    #[cfg(test)]
    pub(crate) fn visible_ids(&self, cx: &App) -> Vec<String> {
        let s = self.state.read(cx);
        (0..)
            .map_while(|ix| s.entry(ix))
            .map(|e| e.item().id.to_string())
            .collect()
    }

    #[cfg(test)]
    pub(crate) fn prompting(&self) -> bool {
        self.prompt.is_some()
    }

    /// Selected row, or the root: the entry an action works on.
    fn selected(&self, cx: &App) -> Option<PathBuf> {
        let sel = self.state.read(cx).selected_item().map(|i| id_path(&i.id));
        sel.or_else(|| self.root.clone())
    }

    fn parent_dir_of(&self, path: &Path) -> PathBuf {
        if self.dirs.contains_key(path) || self.root.as_deref() == Some(path) {
            path.to_path_buf()
        } else {
            path.parent().map_or_default(Path::to_path_buf)
        }
    }

    fn act(&mut self, op: Op, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(p) = self.selected(cx) {
            self.begin(op, p, window, cx);
        }
    }

    pub fn begin(&mut self, op: Op, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let (target, text) = match op {
            Op::Rename => {
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned());
                (path, name.unwrap_or_default())
            }
            _ => (self.parent_dir_of(&path), String::new()),
        };
        self.prompt = Some(Prompt { op, target });
        self.input.update(cx, |i, cx| {
            i.set_value(text, window, cx);
            i.focus(window, cx);
        });
        cx.notify();
    }

    fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.input.read(cx).value().trim().to_owned();
        if !pure::valid_name(&name) {
            notify(window, cx, Level::Warn, "Invalid name");
            return;
        }
        if let Some(p) = self.prompt.take() {
            Self::apply(Job::new(p.op, p.target, &name), window, cx);
        }
        cx.notify();
    }

    /// Create or rename on the background executor.
    pub fn apply(job: Job, window: &mut Window, cx: &mut Context<Self>) {
        let work = job.clone();
        let task = cx.background_spawn(async move {
            match work.op {
                Op::NewFile => fs::create_file(&work.dest, ""),
                Op::NewFolder => fs::create_dir(&work.dest),
                Op::Rename => fs::rename(&work.target, &work.dest),
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            this.update_in(cx, |v, window, cx| v.applied(&job, result, window, cx))
                .ok();
        })
        .detach();
    }

    fn applied(
        &mut self,
        job: &Job,
        result: io::Result<()>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (op, target, dest) = (job.op, &job.target, &job.dest);
        if let Err(e) = result {
            notify(window, cx, Level::Error, format!("{}: {e}", dest.display()));
            return;
        }
        let parent = dest.parent().map_or_default(Path::to_path_buf);
        match op {
            Op::Rename => {
                let (from, to) = (target.clone(), dest.clone());
                self.ws
                    .update(cx, |ws, cx| ws.path_renamed(&from, &to, window, cx));
                self.dirs.retain(|d, _| !d.starts_with(target));
                self.expanded.retain(|d| !d.starts_with(target));
            }
            Op::NewFile => {
                let path = dest.clone();
                self.ws.update(cx, |ws, cx| ws.open_path(path, window, cx));
            }
            Op::NewFolder => {}
        }
        if self.root.as_deref() != Some(&parent) {
            self.expanded.insert(parent.clone());
        }
        self.load(parent, cx);
    }

    pub fn trash(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if self.root.as_deref() == Some(&path) {
            return;
        }
        let p = path.clone();
        let task = cx.background_spawn(async move { fs::move_to_trash(&p) });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            this.update_in(cx, |v, window, cx| match result {
                // The core's watcher marks an open document Deleted.
                Ok(()) => {
                    let parent = path.parent().map_or_default(Path::to_path_buf);
                    v.load(parent, cx);
                }
                Err(e) => notify(window, cx, Level::Error, format!("{}: {e}", path.display())),
            })
            .ok();
        })
        .detach();
    }

    fn copy_path(path: Option<PathBuf>, cx: &mut App) {
        if let Some(p) = path {
            cx.write_to_clipboard(ClipboardItem::new_string(p.display().to_string()));
        }
    }
}

/// One row: icon + label; open files get an accent dot, the active one is highlighted, dirty ones marked.
fn row(
    ws: &Entity<Workspace>,
    guides: &[Guide],
    (ix, entry): (usize, &TreeEntry),
    window: &mut Window,
    cx: &mut App,
) -> ListItem {
    let id = entry.item().id.clone();
    let path = id_path(&id);
    let is_dir = id.ends_with('/');
    let w = ws.read(cx);
    let doc = w.document(&path);
    let (open, dirty) = (
        doc.is_some(),
        doc.is_some_and(fcard_core::Document::is_dirty),
    );
    let active = w.active_document().is_some_and(|d| d.path == path);
    let theme = cx.theme();
    let (fg, list_active, primary) = (theme.foreground, theme.list_active, theme.primary);
    let icon_path = if is_dir {
        if entry.is_expanded() {
            "icons/folder-open.svg"
        } else {
            "icons/folder.svg"
        }
    } else {
        pure::file_icon(&entry.item().label)
    };
    let chevron = match (is_dir, entry.is_expanded()) {
        (false, _) => None,
        (true, true) => Some("icons/chevron-down.svg"),
        (true, false) => Some("icons/chevron-right.svg"),
    };
    let label = entry.item().label.clone();
    let ws = ws.clone();
    let line = h_flex()
        .id(id.clone())
        .w_full()
        .h(rems(ROW_REM))
        .items_center()
        .pl(px(4.))
        .pr_1()
        .gap_1()
        .text_color(fg)
        // The border color is too faint for the guides on dark themes.
        .children(
            guides
                .iter()
                .map(|g| guide(*g, theme.muted_foreground.opacity(0.7))),
        )
        .child(
            div()
                .w(px(12.))
                .flex_none()
                .children(chevron.map(|c| Icon::default().path(c).size(px(12.)).text_color(fg))),
        )
        .child(Icon::default().path(icon_path).size(px(14.)).text_color(fg))
        .child(div().flex_1().min_w_0().child(label))
        .children(dirty.then(|| div().child("\u{25CF}")))
        .children(
            (open && !is_dir).then(|| div().size(px(6.)).flex_none().rounded_full().bg(primary)),
        );
    // The open file's row fades in rather than snapping.
    let look = Highlight {
        color: list_active,
        selected: active,
    };
    let line = fade(id.clone(), line, look, window, cx);
    ListItem::new(ix)
        .py_0()
        .px_0()
        .child(line)
        .on_click(move |ev, window, cx| {
            if !is_dir && !id.ends_with('\0') {
                let p = path.clone();
                // Single click previews and keeps the tree focused (so F2/Delete reach it); double click moves to the editor.
                if ev.click_count() >= 2 {
                    ws.update(cx, |ws, cx| ws.open_path(p, window, cx));
                } else {
                    ws.update(cx, |ws, cx| ws.preview_path(p, window, cx));
                }
            }
        })
}

/// One guide column: a vertical line (full, or top half for the last child) and a stub to the label.
fn guide(g: Guide, color: gpui_kit::Hsla) -> impl IntoElement {
    let (full, stub) = match g {
        Guide::Pass => (true, false),
        Guide::Blank => (false, false),
        Guide::Tee => (true, true),
        Guide::Last => (false, true),
    };
    let line = |d: gpui_kit::Div| d.absolute().bg(color);
    div()
        .relative()
        .w(px(GUIDE))
        .h_full()
        .flex_none()
        .when(full || stub, |d| {
            d.child(
                line(div())
                    .left(px(GUIDE / 2.))
                    .top_0()
                    .w(px(1.))
                    .h(gpui_kit::relative(if full { 1. } else { 0.5 })),
            )
        })
        .when(stub, |d| {
            d.child(
                line(div())
                    .left(px(GUIDE / 2.))
                    .top(gpui_kit::relative(0.5))
                    .w(px(GUIDE / 2.))
                    .h(px(1.)),
            )
        })
}

/// Width of one guide column (one level of indent).
const GUIDE: f32 = 12.;

type MenuAction = fn(&mut TreeView, PathBuf, &mut Window, &mut Context<TreeView>);

fn context_menu(me: &Entity<TreeView>, entry: &TreeEntry, menu: PopupMenu) -> PopupMenu {
    let path = id_path(&entry.item().id);
    let item = |label: &'static str, f: MenuAction| {
        let (me, path) = (me.clone(), path.clone());
        PopupMenuItem::new(label).on_click(move |_, window, cx| {
            me.update(cx, |v, cx| f(v, path.clone(), window, cx));
        })
    };
    menu.item(item("New File", |v, p, w, cx| {
        v.begin(Op::NewFile, p, w, cx);
    }))
    .item(item("New Folder", |v, p, w, cx| {
        v.begin(Op::NewFolder, p, w, cx);
    }))
    .item(item("Rename", |v, p, w, cx| v.begin(Op::Rename, p, w, cx)))
    .item(item("Move to Trash", TreeView::trash))
    .item(item("Copy Path", |_, p, _, cx| {
        TreeView::copy_path(Some(p), cx);
    }))
}

fn cancel_on_escape(me: &Entity<TreeView>, ev: &KeyDownEvent, cx: &mut App) {
    if ev.keystroke.key == "escape" {
        me.update(cx, |v, cx| {
            v.prompt = None;
            cx.notify();
        });
    }
}

impl Render for TreeView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let me = cx.entity();
        let ws = self.ws.clone();
        let menu_owner = me.clone();
        let guides = self.guides.clone();
        let list = tree(&self.state, move |ix, entry, _, window, cx| {
            let g = guides.get(&entry.item().id).map_or(&[][..], Vec::as_slice);
            row(&ws, g, (ix, entry), window, cx)
        })
        .context_menu(move |_, entry, menu, _, _| context_menu(&menu_owner, entry, menu));
        // No background of its own: it sits on the workspace's translucent outer layer.
        v_flex()
            .size_full()
            .on_action(cx.listener(|v, _: &NewFile, w, cx| v.act(Op::NewFile, w, cx)))
            .on_action(cx.listener(|v, _: &NewFolder, w, cx| v.act(Op::NewFolder, w, cx)))
            .on_action(cx.listener(|v, _: &RenameEntry, w, cx| v.act(Op::Rename, w, cx)))
            .on_action(cx.listener(|v, _: &MoveToTrash, w, cx| {
                if let Some(p) = v.selected(cx) {
                    v.trash(p, w, cx);
                }
            }))
            .on_action(cx.listener(|v, _: &CopyPath, _, cx| Self::copy_path(v.selected(cx), cx)))
            .children(self.prompt.as_ref().map(|_| {
                div()
                    .id("tree-prompt")
                    .p_1()
                    .on_key_down(move |ev, _, cx| cancel_on_escape(&me, ev, cx))
                    .child(Input::new(&self.input))
            }))
            .child(div().flex_1().min_h_0().child(list))
    }
}
