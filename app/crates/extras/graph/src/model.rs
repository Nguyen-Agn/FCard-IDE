//! The project as a link graph (Java type references, markdown links), scanned on the background
//! executor and shared by the local and the global view.

use std::{
    path::{Path, PathBuf},
    rc::Rc,
};

use fcard_core::{Workspace, WorkspaceEvent, section};
use fcard_io::fs;
use fcard_logic::{
    graph::{self, FileFacts, GraphData, GraphSettings, NodeKind},
    markdown,
    outline::code::Lang,
};
use gpui_kit::{App, AppContext as _, Context, Entity, Task};

/// shortcut: scans at most this many graph files; an incremental index beyond that.
const MAX_FILES: usize = 4000;

#[derive(Default)]
pub struct Model {
    root: Option<PathBuf>,
    /// The scanned project; node paths are relative to `root`.
    full: Rc<GraphData>,
    /// `full` as the settings show it (what both views draw from).
    pub data: Rc<GraphData>,
    pub settings: GraphSettings,
    /// `files.exclude`: the graph holds what the tree shows.
    exclude: Vec<String>,
    /// Running scan; `None` once its result is in.
    scanning: Option<Task<()>>,
}

impl Model {
    pub fn new(settings: GraphSettings, exclude: Vec<String>, cx: &mut App) -> Entity<Self> {
        cx.new(|_| Self {
            settings,
            exclude,
            ..Self::default()
        })
    }

    /// Re-derive `data` from the scan (settings changed or a new scan arrived).
    fn reapply(&mut self, cx: &mut Context<Self>) {
        self.data = Rc::new(graph::apply(&self.full, &self.settings));
        cx.notify();
    }

    pub fn on_event(&mut self, ev: &WorkspaceEvent, cx: &mut Context<Self>) {
        match ev {
            WorkspaceEvent::ProjectOpened { root } => {
                self.root = Some(root.clone());
                self.rescan(cx);
            }
            // Links live in the text, so a save can change edges.
            WorkspaceEvent::FilesChanged(_) | WorkspaceEvent::DocumentSaved(_) => self.rescan(cx),
            WorkspaceEvent::ProjectClosing => {
                *self = Self {
                    settings: std::mem::take(&mut self.settings),
                    exclude: std::mem::take(&mut self.exclude),
                    ..Self::default()
                };
                cx.notify();
            }
            WorkspaceEvent::SettingsChanged(s) => {
                if s.files_exclude != self.exclude {
                    self.exclude.clone_from(&s.files_exclude);
                    self.rescan(cx);
                }
                let settings = section::<GraphSettings>(s, "graph");
                if settings.text != self.settings.text {
                    self.settings = settings;
                    self.rescan(cx); // which files are nodes changed
                } else if settings != self.settings {
                    self.settings = settings;
                    self.reapply(cx);
                }
            }
            _ => {}
        }
    }

    /// Absolute path of a node path (relative to the root).
    pub fn absolute(&self, rel: &str) -> Option<PathBuf> {
        Some(self.root.as_ref()?.join(rel))
    }

    pub fn scanning(&self) -> bool {
        self.scanning.is_some()
    }

    /// Node path of a file (relative to the root).
    pub fn relative(&self, path: &Path) -> Option<String> {
        let rel = path.strip_prefix(self.root.as_ref()?).ok()?;
        Some(rel.to_string_lossy().into_owned())
    }

    /// Node of a symbol (innermost that has one) in a file, else of the file.
    pub fn index_of(&self, path: &Path, symbol: &[String]) -> Option<usize> {
        graph::node_of(&self.data, &self.relative(path)?, symbol)
    }

    fn rescan(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else {
            return;
        };
        let (exclude, text) = (self.exclude.clone(), self.settings.text.clone());
        let task = cx.background_spawn(async move { scan(&root, &exclude, &text) });
        self.scanning = Some(cx.spawn(async move |this, cx| {
            let data = task.await;
            this.update(cx, |m, cx| {
                m.scanning = None;
                m.full = Rc::new(data);
                m.reapply(cx);
            })
            .ok();
        }));
    }
}

/// shortcut: walks at most this many entries; an incremental index beyond that.
const MAX_ENTRIES: usize = 50_000;

/// Every Java, markdown and plain-text (`text`: extensions) file under `root` and the links
/// between them (blocking).
/// Not `rg --files`: a gitignored folder the tree shows (e.g. `demo/`) belongs in the graph too.
pub fn scan(root: &Path, exclude: &[String], text: &[String]) -> GraphData {
    // Hidden entries (`.claude`, `.github`) are tooling, not project content.
    let hidden = |p: &PathBuf| {
        p.strip_prefix(root)
            .is_ok_and(|r| r.iter().any(|c| c.to_string_lossy().starts_with('.')))
    };
    let mut files = fs::walk_files(root, exclude, MAX_ENTRIES);
    files.retain(|p| !hidden(p));
    let facts: Vec<_> = files
        .iter()
        .filter_map(|p| facts(root, p, text))
        .take(MAX_FILES)
        .collect();
    let mut data = graph::build(&facts);
    // The root folder is named after the project rather than "/".
    if let Some(name) = root.file_name()
        && let Some(n) = data
            .nodes
            .iter_mut()
            .find(|n| n.kind == NodeKind::Folder && n.path.is_empty())
    {
        n.label = name.to_string_lossy().into_owned();
    }
    data
}

fn facts(root: &Path, path: &Path, text: &[String]) -> Option<FileFacts> {
    let kind = match path.extension()?.to_str()? {
        "java" | "go" | "rs" => NodeKind::Class,
        "md" => NodeKind::Markdown,
        e if text.iter().any(|t| t.eq_ignore_ascii_case(e)) => NodeKind::Text,
        _ => return None,
    };
    let rel = path.strip_prefix(root).ok()?.to_string_lossy().into_owned();
    let mut f = FileFacts {
        path: rel,
        kind,
        ..FileFacts::default()
    };
    if kind == NodeKind::Text {
        return Some(f);
    }
    let text = fs::load(path).ok()?.text;
    if kind == NodeKind::Markdown {
        f.links = markdown::links(&text);
    } else {
        let ext = path.extension().and_then(|e| e.to_str());
        if let Some(lang) = ext.and_then(Lang::of_extension) {
            (f.types, f.declared, f.refs) = graph::code_facts(lang, &text);
            f.kind = NodeKind::Other;
        } else {
            (f.kind, f.declared, f.refs) = graph::java_facts(&text);
            f.types = graph::java_types(&text);
        }
        // The types carry the class colors; the file is a plain node above them.
        if !f.types.is_empty() {
            f.kind = NodeKind::Other;
        }
    }
    Some(f)
}

/// Path of the active document, if any.
pub fn active_path(cx: &App) -> Option<PathBuf> {
    let ws = Workspace::global(cx);
    let ws = ws.read(cx);
    ws.active_document().map(|d| d.path.clone())
}
