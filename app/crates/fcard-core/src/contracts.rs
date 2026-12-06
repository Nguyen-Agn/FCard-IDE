//! The contract extras code against (design 5.2): lifecycle, commands, slots, events, settings.

use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
};

use fcard_io::watch::FsChange;
use fcard_logic::{
    config::Settings,
    focus::LineEdit,
    outline::{Outline, SymbolPath, TypeView},
};
use gpui_kit::{Action, AnyView, App, Window};
use serde::{Serialize, de::DeserializeOwned};

/// Where an extra can put a view. `Center` belongs to the core (document tabs); the left column
/// holds the views from [`ExtraHost::left_view`], one shown at a time; [`ExtraHost::center_tab`]
/// adds an extra's own tab in `Center`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Slot {
    Right,
    Bottom,
    Overlay,
    /// Small items on the status bar; many allowed.
    Status,
}

/// A place in a file: the unit of navigation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Location {
    pub path: PathBuf,
    /// 0-based line.
    pub line: u32,
    /// Optional symbol target (design 5.3), e.g. a method to focus on.
    pub symbol: Option<SymbolPath>,
}

impl Location {
    /// A plain line target (no symbol).
    pub fn line(path: PathBuf, line: u32) -> Self {
        Self {
            path,
            line,
            symbol: None,
        }
    }
}

/// Registered by a language extra; the core picks the first whose `handles(path)` is true.
pub trait StructureProvider: Send + Sync + 'static {
    fn handles(&self, path: &Path) -> bool;
    /// Runs on the background executor.
    fn outline(&self, text: &str, version: u64) -> Outline;
    fn type_view(&self, text: &str, outline: &Outline, path: &[String]) -> Option<TypeView>;
    /// How to run the program in `src` (e.g. its main class); `None` = not runnable.
    /// Runs on the background executor; may read project files through `fcard-io`.
    fn run_spec(&self, _root: &Path, _src: &Source<'_>) -> Option<TaskSpec> {
        None
    }
    /// How to run the test `symbol` (a method path) in `src`; background like `run_spec`.
    fn test_spec(&self, _root: &Path, _src: &Source<'_>, _symbol: &[String]) -> Option<TaskSpec> {
        None
    }
}

/// One document as the buffer holds it (unsaved edits included).
pub struct Source<'a> {
    pub path: &'a Path,
    pub text: &'a str,
    pub outline: &'a Outline,
}

/// A command to run in a terminal: a program and its arguments, never a shell string [S3].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskSpec {
    /// Tab title, e.g. "Run".
    pub title: String,
    pub program: OsString,
    pub args: Vec<OsString>,
    pub cwd: PathBuf,
    pub env: Vec<(OsString, OsString)>,
    /// Reuse the terminal of a finished task with the same title instead of opening another.
    pub reuse: bool,
}

pub type TaskId = u64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskState {
    Running,
    /// Exit code; `None` when killed by a signal or unknown.
    Exited(Option<i32>),
    /// Unknown id (closed terminal).
    Gone,
}

/// Runs tasks interactively; offered by the terminal extra, used by others (run) [K2].
pub trait TaskHost {
    fn run(&self, spec: TaskSpec, window: &mut Window, cx: &mut App) -> anyhow::Result<TaskId>;
    /// SIGTERM to the whole process group, SIGKILL 3 s later.
    fn stop(&self, id: TaskId, cx: &mut App);
    fn state(&self, id: TaskId, cx: &App) -> TaskState;
}

struct TaskHostGlobal(Rc<dyn TaskHost>);
impl gpui_kit::Global for TaskHostGlobal {}

/// Offer the task host (one per app; the last call wins). Call from `Extra::activate`.
pub fn set_task_host(host: Rc<dyn TaskHost>, cx: &mut App) {
    cx.set_global(TaskHostGlobal(host));
}

/// The task host, if an extra offers one (else Run is dimmed).
pub fn task_host(cx: &App) -> Option<Rc<dyn TaskHost>> {
    cx.try_global::<TaskHostGlobal>().map(|g| g.0.clone())
}

/// One workspace symbol (a search result).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SymbolHit {
    pub name: String,
    /// Where it is declared, e.g. the class of a method, or the package; may be empty.
    pub container: String,
    pub kind: fcard_logic::outline::SymbolKind,
    /// path + 0-based line of the declaration; `symbol` None.
    pub location: Location,
}

/// Searches symbols across the project (a language server); offered by a language extra.
pub trait SymbolSearch {
    fn search(&self, query: &str, cx: &mut App) -> gpui_kit::Task<anyhow::Result<Vec<SymbolHit>>>;
}

struct SymbolSearchGlobal(Rc<dyn SymbolSearch>);
impl gpui_kit::Global for SymbolSearchGlobal {}

/// Offer symbol search (one per app; the last call wins). Call from `Extra::activate`.
pub fn set_symbol_search(search: Rc<dyn SymbolSearch>, cx: &mut App) {
    cx.set_global(SymbolSearchGlobal(search));
}

/// The symbol search, if an extra offers one.
pub fn symbol_search(cx: &App) -> Option<Rc<dyn SymbolSearch>> {
    cx.try_global::<SymbolSearchGlobal>().map(|g| g.0.clone())
}

/// One edit, as byte offsets (old range replaced by `start_byte..new_end_byte`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextChange {
    pub start_byte: usize,
    pub old_end_byte: usize,
    pub new_end_byte: usize,
}

/// A document is identified by its absolute path.
pub type DocumentId = PathBuf;

/// Emitted by the workspace; extras subscribe with [`ExtraHost::on_event`].
#[derive(Clone)]
pub enum WorkspaceEvent {
    ProjectOpened {
        root: PathBuf,
    },
    ProjectClosing,
    DocumentOpened(DocumentId),
    DocumentClosed(DocumentId),
    DocumentEdited {
        id: DocumentId,
        version: u64,
        changes: Arc<[TextChange]>,
        /// The same edits in lines (for `fcard_logic::focus::map_lines`).
        lines: Arc<[LineEdit]>,
    },
    /// A fresh outline is stored; read it with `Workspace::outline`.
    OutlineChanged(PathBuf),
    DocumentSaved(DocumentId),
    FilesChanged(Arc<[FsChange]>),
    LocationChanged(Location),
    /// `Workspace::open_symbol` was called (panel, search...): a request to focus that symbol.
    SymbolOpened(Location),
    SettingsChanged(Arc<Settings>),
}

/// A command: an action, a title, a default key and an optional hub cell.
pub struct Command {
    /// Stable id; the key of this command in `settings.keymap`.
    pub id: &'static str,
    pub action: Box<dyn Action>,
    pub title: &'static str,
    /// Lucide asset path (`icons/<name>.svg`) drawn in the hub; the palette uses `title`.
    pub icon: &'static str,
    pub default_key: Option<&'static str>,
    /// `(group, position)`: the order of this button in the hub, which wraps to its width;
    /// `None` = keyboard only.
    pub hub: Option<(usize, usize)>,
    /// The hub button is dimmed when this returns false.
    pub enabled: fn(&App) -> bool,
}

pub type ViewBuilder = Box<dyn FnOnce(&mut Window, &mut App) -> AnyView>;
pub type EventHandler = Rc<dyn Fn(&WorkspaceEvent, &mut Window, &mut App)>;

/// A feature plugged into the core. Extras never depend on each other.
pub trait Extra {
    fn id(&self) -> &'static str;
    /// Register only; no I/O here.
    fn activate(&self, host: &mut ExtraHost, cx: &mut App) -> anyhow::Result<()>;
    /// A language this extra adds, listed under Extensions (also while it is turned off).
    fn package(&self) -> Option<Package> {
        None
    }
}

/// One row of the Extensions tab.
#[derive(Clone, Copy, Debug)]
pub struct Package {
    pub title: &'static str,
    /// The language server it needs.
    pub server: &'static str,
    /// Program and arguments that install the server; `None` = by hand.
    pub install: Option<(&'static str, &'static [&'static str])>,
}

/// What one extra may do while it activates.
pub struct ExtraHost {
    settings: Arc<Settings>,
    session: serde_json::Map<String, serde_json::Value>,
    id: &'static str,
    pub(crate) commands: Vec<Command>,
    pub(crate) views: Vec<(Slot, ViewBuilder)>,
    pub(crate) handlers: Vec<EventHandler>,
    pub(crate) providers: Vec<Arc<dyn StructureProvider>>,
    pub(crate) left: Vec<(&'static str, &'static str, ViewBuilder)>,
    pub(crate) tabs: Vec<(&'static str, &'static str, ViewBuilder)>,
    /// Default sections the extras read, written out when settings.toml is first opened.
    pub(crate) defaults: serde_json::Map<String, serde_json::Value>,
}

impl ExtraHost {
    pub(crate) fn new(
        id: &'static str,
        settings: Arc<Settings>,
        session: serde_json::Map<String, serde_json::Value>,
    ) -> Self {
        Self {
            settings,
            session,
            id,
            commands: Vec::new(),
            views: Vec::new(),
            handlers: Vec::new(),
            providers: Vec::new(),
            left: Vec::new(),
            tabs: Vec::new(),
            defaults: serde_json::Map::new(),
        }
    }

    pub fn command(&mut self, command: Command) {
        self.commands.push(command);
    }

    /// Put a view in a slot; built once the window exists.
    pub fn view(
        &mut self,
        slot: Slot,
        build: impl FnOnce(&mut Window, &mut App) -> AnyView + 'static,
    ) {
        self.views.push((slot, Box::new(build)));
    }

    /// A view in the left column, picked by its title and icon (`icons/<name>.svg`) in the
    /// switch bar; the first registered is shown first. See
    /// [`Workspace::show_left`](crate::Workspace::show_left).
    pub fn left_view(
        &mut self,
        title: &'static str,
        icon: &'static str,
        build: impl FnOnce(&mut Window, &mut App) -> AnyView + 'static,
    ) {
        self.left.push((title, icon, Box::new(build)));
    }

    /// A tab of the extra's own before the document tabs in `Center` (e.g. the global graph);
    /// hidden until [`Workspace::show_extra_tab`](crate::Workspace::show_extra_tab). One per app.
    /// Drawn as `icon` (`icons/<name>.svg`) with `title` as its tooltip.
    pub fn center_tab(
        &mut self,
        title: &'static str,
        icon: &'static str,
        build: impl FnOnce(&mut Window, &mut App) -> AnyView + 'static,
    ) {
        self.tabs.push((title, icon, Box::new(build)));
    }

    /// Offer structure (outline, type view) for the files the provider handles.
    pub fn structure_provider(&mut self, provider: Arc<dyn StructureProvider>) {
        self.providers.push(provider);
    }

    pub fn on_event(&mut self, f: impl Fn(&WorkspaceEvent, &mut Window, &mut App) + 'static) {
        self.handlers.push(Rc::new(f));
    }

    /// The whole settings (e.g. `files_exclude`), as at startup; later changes arrive as `SettingsChanged`.
    pub fn global_settings(&self) -> Arc<Settings> {
        self.settings.clone()
    }

    /// This extra's section of `settings.toml` (defaults when absent or invalid). The defaults
    /// are also listed in a fresh settings.toml, so the user sees what can be changed.
    pub fn settings<T: DeserializeOwned + Default + Serialize>(&mut self) -> T {
        if let Ok(v) = serde_json::to_value(T::default()) {
            self.defaults.insert(self.id.to_owned(), v);
        }
        section(&self.settings, self.id)
    }

    /// This extra's section of `session.json` (defaults when absent or invalid).
    pub fn session<T: DeserializeOwned + Default>(&self) -> T {
        self.session
            .get(self.id)
            .and_then(|v| serde_json::from_value(v.clone()).ok())
            .unwrap_or_default()
    }
}

/// Read one extra's typed section out of settings (also for `SettingsChanged`).
pub fn section<T: DeserializeOwned + Default>(settings: &Settings, id: &str) -> T {
    settings
        .sections
        .get(id)
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default()
}
