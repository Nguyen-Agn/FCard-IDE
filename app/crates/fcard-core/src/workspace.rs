//! Workspace: window, layout of the slots, extra lifecycle, project and session.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use fcard_io::{store, watch::Watcher};
use fcard_logic::{
    config::{Session, Settings},
    nav::History,
};
use gpui_kit::{
    AnyView, AnyWindowHandle, App, AppContext as _, Context, Entity, FocusHandle, Global,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, ScrollHandle, Styled as _,
    Task, TitlebarOptions, Window, WindowBackgroundAppearance, WindowOptions,
    component::{ActiveTheme as _, Theme, h_resizable, resizable_panel, v_flex, v_resizable},
    div, px,
};

use crate::{
    commands::{self, Commands},
    contracts::{
        EventHandler, Extra, ExtraHost, Location, Slot, StructureProvider, ViewBuilder,
        WorkspaceEvent,
    },
    documents::Document,
    hub::{HUB_WIDTH, render_hub},
    notify::{Level, Notice, notify},
    watch::Batch,
};

const LEFT_WIDTH: f32 = 240.0;
const RIGHT_WIDTH: f32 = 300.0;
const BOTTOM_HEIGHT: f32 = 200.0;
/// Gap around the floating center cards (Zen-style layout).
const CARD_GAP: f32 = 6.0;

/// Everything the binary hands to the core.
pub struct Boot {
    pub settings: Settings,
    pub session: Session,
    /// Messages to show once the window exists (settings warnings, crash reports...).
    pub notices: Vec<Notice>,
    pub extras: Vec<Box<dyn Extra>>,
    /// Command line argument: a folder or a file.
    pub open: Option<PathBuf>,
    pub start: Instant,
    pub config_dir: PathBuf,
    /// False in tests: no session, backup or config-watch files are touched.
    pub persist: bool,
}

/// Where a workspace starts: project folder, tabs, active tab.
pub(crate) struct Start {
    pub root: Option<PathBuf>,
    pub tabs: Vec<PathBuf>,
    pub active: Option<usize>,
}

impl Start {
    fn from_arg(arg: PathBuf, is_dir: bool) -> Self {
        if is_dir {
            Self {
                root: Some(arg),
                tabs: Vec::new(),
                active: None,
            }
        } else {
            let root = arg.parent().map(Path::to_path_buf);
            Self {
                root,
                tabs: vec![arg],
                active: Some(0),
            }
        }
    }
}

/// `path` made absolute against the working directory, `..` folded lexically (no file system
/// access): language servers report normalized paths, which must equal document ids.
fn absolute(path: PathBuf) -> PathBuf {
    let abs = std::path::absolute(&path).unwrap_or(path);
    let mut out = PathBuf::new();
    for c in abs.components() {
        match c {
            std::path::Component::ParentDir => {
                out.pop();
            }
            std::path::Component::CurDir => {}
            other => out.push(other),
        }
    }
    out
}

const ZOOM_STEP: f32 = 0.1;
const ZOOM_MIN: f32 = 0.5;
const ZOOM_MAX: f32 = 3.0;
/// UI text size in px at zoom 1.0; this is also the window rem, so `rems(1.)` is one UI line of text.
const BASE_REM: f32 = 12.0;
/// Height of a dense row (tree, lists, tab strips, status bar) in rems.
pub const ROW_REM: f32 = 22.0 / BASE_REM;

struct Handle(Entity<Workspace>);
impl Global for Handle {}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Page {
    Extensions,
    Settings,
}

pub struct Workspace {
    pub(crate) focus: FocusHandle,
    pub(crate) root: Option<PathBuf>,
    pub(crate) docs: Vec<Document>,
    pub(crate) active: Option<usize>,
    pub(crate) settings: Arc<Settings>,
    pub(crate) session: Session,
    pub(crate) commands: Commands,
    /// `(extra id, language)` of every built-in extra that adds one.
    pub(crate) packages: Vec<(&'static str, crate::contracts::Package)>,
    pub(crate) slots: HashMap<Slot, AnyView>,
    /// Left-column views (title, icon, view) and the index of the one shown.
    pub(crate) left: Vec<(&'static str, &'static str, AnyView)>,
    pub(crate) left_shown: usize,
    /// An extra's tab in `Center` and whether it is the one shown.
    pub(crate) extra_tab: Option<(&'static str, &'static str, AnyView)>,
    pub(crate) extra_tab_shown: bool,
    /// The Extensions tab: `None` closed, else whether it is the one shown.
    pub(crate) extensions: Option<bool>,
    /// What the page tab shows.
    pub(crate) page: Page,
    /// The last write of settings.toml; the next one waits for it.
    pub(crate) settings_write: Option<Task<()>>,
    /// Extras' default settings sections (for a fresh settings.toml).
    pub(crate) setting_defaults: serde_json::Map<String, serde_json::Value>,
    pub(crate) tab_scroll: ScrollHandle,
    /// Paths of closed tabs, last closed last.
    pub(crate) closed: Vec<PathBuf>,
    /// Tab-strip child last scrolled into view, to scroll only on change.
    pub(crate) tab_scrolled: Option<usize>,
    pub(crate) status: Vec<AnyView>,
    pub(crate) handlers: Rc<Vec<EventHandler>>,
    pub(crate) providers: Vec<Arc<dyn StructureProvider>>,
    pub(crate) history: History<Location>,
    pub(crate) persist: bool,
    pub(crate) config_dir: PathBuf,
    pub(crate) tx: async_channel::Sender<Batch>,
    pub(crate) project_watcher: Option<Watcher>,
    pub(crate) config_watcher: Option<Watcher>,
    start: Instant,
    first_frame_logged: bool,
    session_task: Option<Task<()>>,
    pub(crate) pump: Option<Task<()>>,
}

/// What the activated extras contribute to a workspace.
struct Parts {
    views: Vec<(Slot, ViewBuilder)>,
    left: Vec<(&'static str, &'static str, ViewBuilder)>,
    tabs: Vec<(&'static str, &'static str, ViewBuilder)>,
    defaults: serde_json::Map<String, serde_json::Value>,
    handlers: Vec<EventHandler>,
    providers: Vec<Arc<dyn StructureProvider>>,
}

struct Activated {
    commands: Vec<crate::contracts::Command>,
    views: Vec<(Slot, ViewBuilder)>,
    left: Vec<(&'static str, &'static str, ViewBuilder)>,
    tabs: Vec<(&'static str, &'static str, ViewBuilder)>,
    defaults: serde_json::Map<String, serde_json::Value>,
    handlers: Vec<EventHandler>,
    providers: Vec<Arc<dyn StructureProvider>>,
    notices: Vec<Notice>,
}

/// Activate every extra not disabled in settings; one that fails is skipped and reported (K1).
fn activate_all(boot: &Boot, settings: &Arc<Settings>, cx: &mut App) -> Activated {
    let mut out = Activated {
        commands: commands::core_commands(),
        views: Vec::new(),
        left: Vec::new(),
        tabs: Vec::new(),
        defaults: serde_json::Map::new(),
        handlers: Vec::new(),
        providers: Vec::new(),
        notices: Vec::new(),
    };
    for extra in &boot.extras {
        let id = extra.id();
        if settings.extras_disabled.iter().any(|d| d == id) {
            log::info!("extra {id} disabled in settings");
            continue;
        }
        let mut host = ExtraHost::new(id, settings.clone(), boot.session.extras.clone());
        match extra.activate(&mut host, cx) {
            Ok(()) => {
                out.commands.append(&mut host.commands);
                out.views.append(&mut host.views);
                out.left.append(&mut host.left);
                out.tabs.append(&mut host.tabs);
                out.defaults.append(&mut host.defaults);
                out.handlers.append(&mut host.handlers);
                out.providers.append(&mut host.providers);
            }
            Err(e) => {
                log::error!("extra {id} failed to activate: {e:#}");
                out.notices.push((
                    Level::Error,
                    format!("Extra \"{id}\" could not start and was turned off ({e}). Everything else works; see the log for details."),
                ));
            }
        }
    }
    out
}

/// Open the main window (design 6.1 steps 2-3) and start the workspace in it.
pub fn open_workspace(
    cx: &mut App,
    mut boot: Boot,
) -> anyhow::Result<(AnyWindowHandle, Entity<Workspace>)> {
    let settings = Arc::new(std::mem::take(&mut boot.settings));
    let mut act = activate_all(&boot, &settings, cx);
    let (commands, warnings) =
        Commands::bind(std::mem::take(&mut act.commands), &settings.keymap, cx);
    act.notices
        .extend(warnings.into_iter().map(|w| (Level::Warn, w)));
    let options = WindowOptions {
        titlebar: Some(TitlebarOptions {
            title: Some("FCard".into()),
            ..Default::default()
        }),
        window_background: WindowBackgroundAppearance::Transparent,
        ..Default::default()
    };
    let (window, ws) = gpui_kit::open_window(options, cx, move |window, cx| {
        let ws = cx.new(|cx| Workspace::new(&boot, settings.clone(), commands, cx));
        cx.set_global(Handle(ws.clone()));
        ws.update(cx, |w, cx| {
            let parts = Parts {
                views: act.views,
                left: act.left,
                tabs: act.tabs,
                defaults: act.defaults,
                handlers: act.handlers,
                providers: act.providers,
            };
            w.install(parts, window, cx);
            w.start(boot.open, &boot.session, window, cx);
        });
        // The window's Root does not exist yet; notify once it does.
        let notices: Vec<Notice> = boot.notices.into_iter().chain(act.notices).collect();
        window.defer(cx, move |window, cx| {
            for (level, text) in notices {
                notify(window, cx, level, text);
            }
        });
        ws
    })?;
    Ok((window, ws))
}

impl Workspace {
    /// The workspace of the running app (for extras that open files).
    pub fn global(cx: &App) -> Entity<Self> {
        cx.global::<Handle>().0.clone()
    }

    fn new(
        boot: &Boot,
        settings: Arc<Settings>,
        commands: Commands,
        cx: &mut Context<Self>,
    ) -> Self {
        let (tx, _) = async_channel::unbounded();
        Self {
            focus: cx.focus_handle(),
            root: None,
            docs: Vec::new(),
            active: None,
            settings,
            session: boot.session.clone(),
            commands,
            packages: boot
                .extras
                .iter()
                .filter_map(|e| e.package().map(|p| (e.id(), p)))
                .collect(),
            slots: HashMap::new(),
            left: Vec::new(),
            left_shown: 0,
            extra_tab: None,
            extra_tab_shown: false,
            extensions: None,
            page: Page::Extensions,
            settings_write: None,
            setting_defaults: serde_json::Map::new(),
            tab_scroll: ScrollHandle::new(),
            closed: Vec::new(),
            tab_scrolled: None,
            status: Vec::new(),
            handlers: Rc::new(Vec::new()),
            providers: Vec::new(),
            history: History::new(),
            persist: boot.persist,
            config_dir: boot.config_dir.clone(),
            tx,
            project_watcher: None,
            config_watcher: None,
            start: boot.start,
            first_frame_logged: false,
            session_task: None,
            pump: None,
        }
    }

    fn install(&mut self, parts: Parts, window: &mut Window, cx: &mut Context<Self>) {
        let Parts {
            views,
            left,
            tabs,
            defaults,
            handlers,
            providers,
        } = parts;
        for (slot, build) in views {
            let view = build(window, cx);
            if slot == Slot::Status {
                self.status.push(view);
            } else if self.slots.insert(slot, view).is_some() {
                log::warn!("slot {slot:?} is already taken; the later view wins");
            }
        }
        for (title, icon, build) in left {
            self.left.push((title, icon, build(window, cx)));
        }
        self.setting_defaults = defaults;
        for (title, icon, build) in tabs {
            if self
                .extra_tab
                .replace((title, icon, build(window, cx)))
                .is_some()
            {
                log::warn!("a center tab is already taken; the later one ({title}) wins");
            }
        }
        self.handlers = Rc::new(handlers);
        self.providers = providers;
        let ws = cx.entity();
        window.on_window_should_close(cx, move |window, cx| {
            ws.update(cx, |w, cx| w.should_close(window, cx))
        });
        cx.observe_window_activation(window, |ws, window, cx| {
            if !window.is_window_active() {
                ws.autosave_all(window, cx);
            }
        })
        .detach();
        cx.on_app_quit(|ws, cx| {
            let snapshot = ws.persist.then(|| ws.snapshot());
            cx.background_spawn(async move { write_snapshot(snapshot.as_ref()) })
        })
        .detach();
        self.focus.focus(window, cx);
    }

    /// Restore the session or open the command-line target (design 6.1 step 4).
    fn start(
        &mut self,
        open: Option<PathBuf>,
        session: &Session,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.start_pump(window, cx);
        self.watch_config(cx);
        self.init_theme(window, cx);
        if let Some(arg) = open {
            Self::open_argument(arg, window, cx);
        } else {
            let tabs = session.tabs.clone();
            let start = Start {
                root: session.project.clone(),
                tabs,
                active: session.active,
            };
            self.begin(start, window, cx);
        }
        self.check_backups(window, cx);
    }

    /// A folder opens as a project; a file opens in its parent folder.
    fn open_argument(arg: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let probe = arg.clone();
        let task = cx.background_spawn(async move { probe.is_dir() });
        cx.spawn_in(window, async move |this, cx| {
            let is_dir = task.await;
            this.update_in(cx, |ws, window, cx| {
                ws.begin(Start::from_arg(arg, is_dir), window, cx);
            })
            .ok();
        })
        .detach();
    }

    /// Set the project and its tabs; only the active tab is loaded now.
    pub(crate) fn begin(&mut self, start: Start, window: &mut Window, cx: &mut Context<Self>) {
        // Document ids are absolute: `fcard ../demo` or an old session must not leak relative paths.
        let start = Start {
            root: start.root.map(absolute),
            tabs: start.tabs.into_iter().map(absolute).collect(),
            active: start.active,
        };
        self.root.clone_from(&start.root);
        for path in start.tabs {
            self.add_doc(path, window, cx);
        }
        if let Some(root) = start.root {
            self.watch_project(root.clone(), cx);
            self.emit(WorkspaceEvent::ProjectOpened { root }, window, cx);
        }
        if let Some(ix) = start.active.filter(|ix| *ix < self.docs.len()) {
            self.activate(ix, true, window, cx);
        }
        cx.notify();
    }

    pub(crate) fn emit(&self, event: WorkspaceEvent, window: &Window, cx: &mut App) {
        if self.handlers.is_empty() {
            return;
        }
        let handlers = self.handlers.clone();
        window.defer(cx, move |window, cx| {
            for h in handlers.iter() {
                h(&event, window, cx);
            }
        });
    }

    pub(crate) fn start_elapsed_ms(&self) -> u128 {
        self.start.elapsed().as_millis()
    }

    /// Every registered command and its effective key (for the command palette).
    pub fn commands(&self) -> &Commands {
        &self.commands
    }

    pub fn root(&self) -> Option<&Path> {
        self.root.as_deref()
    }

    pub(crate) fn snapshot(&self) -> Session {
        let real = |d: &&Document| !d.virtual_doc;
        let active = self.active.and_then(|a| {
            let d = self.docs.get(a)?;
            real(&d).then(|| self.docs.iter().take(a).filter(real).count())
        });
        Session {
            project: self.root.clone(),
            tabs: self
                .docs
                .iter()
                .filter(real)
                .map(|d| d.path.clone())
                .collect(),
            active,
            zoom: self.session.zoom,
            extras: self.session.extras.clone(),
        }
    }

    /// Current zoom factor (session value, 1.0 = settings font size).
    pub fn zoom(&self) -> f32 {
        self.session.zoom
    }

    /// Effective code font size in px (editor and terminal): `editor.font_size * zoom`.
    pub fn effective_font_size(&self) -> f32 {
        self.settings.editor.font_size * self.session.zoom
    }

    /// Zoom is saved in the session, never in settings.toml.
    pub(crate) fn set_zoom(&mut self, zoom: f32, window: &mut Window, cx: &mut Context<Self>) {
        // Round to 2 decimals so repeated steps do not drift (0.1 + 0.1 + ...).
        self.session.zoom = ((zoom * 100.0).round() / 100.0).clamp(ZOOM_MIN, ZOOM_MAX);
        self.apply_scale(window, cx);
        self.schedule_session(cx);
    }

    /// Scale the whole UI: rem size (panels, tabs, tree) and the theme's text sizes (editor).
    pub(crate) fn apply_scale(&self, window: &mut Window, cx: &mut Context<Self>) {
        let zoom = self.session.zoom;
        window.set_rem_size(px(BASE_REM * zoom));
        let theme = Theme::global_mut(cx);
        theme.font_size = px(BASE_REM * zoom);
        theme.mono_font_size = px(self.effective_font_size());
        cx.notify();
    }

    /// An extra stores its session section (saved 1 s later).
    pub fn set_extra_session(
        &mut self,
        id: &str,
        value: serde_json::Value,
        cx: &mut Context<Self>,
    ) {
        self.session.extras.insert(id.to_owned(), value);
        self.schedule_session(cx);
    }

    /// Write the session 1 s after the last change (design 5.1 State).
    pub(crate) fn schedule_session(&mut self, cx: &mut Context<Self>) {
        if !self.persist {
            return;
        }
        self.session_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            let Ok(s) = this.update(cx, |w, _| w.snapshot()) else {
                return;
            };
            cx.background_spawn(async move { write_session(&s) }).await;
        }));
    }

    /// Replace the project (caller already dealt with dirty documents).
    pub(crate) fn open_project(
        &mut self,
        root: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.root.is_some() {
            self.emit(WorkspaceEvent::ProjectClosing, window, cx);
        }
        let ids: Vec<_> = (self.docs.drain(..))
            .filter(|d| !d.virtual_doc)
            .map(|d| d.path)
            .collect();
        for id in ids {
            self.emit(WorkspaceEvent::DocumentClosed(id), window, cx);
        }
        self.active = None;
        self.history = History::new();
        self.begin(Start::from_arg(root, true), window, cx);
        self.schedule_session(cx);
    }
}

fn write_snapshot(s: Option<&Session>) {
    if let Some(s) = s {
        write_session(s);
    }
}

fn write_session(s: &Session) {
    if let Err(e) = store::write_session(s) {
        log::warn!("cannot write session: {e}");
    }
}

impl Workspace {
    /// Left | center over bottom | right over hub, every divider draggable.
    fn render_columns(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let left = self.render_left(window, cx);
        let (right, bottom_view) = (
            self.slots.get(&Slot::Right).cloned(),
            self.slots.get(&Slot::Bottom).cloned(),
        );
        // Hub at the foot of the right column, as tall as its wrapped rows (every button shows at
        // any column width; past `MAX_ROWS` it scrolls).
        let right_col = v_flex()
            .size_full()
            .child(div().flex_1().min_h_0().children(right))
            .child(render_hub(&self.commands, window, cx));
        let card_bg = cx.theme().background;
        let middle = v_resizable("ws-middle")
            .with_handle_appearance(no_hairline())
            .child(
                resizable_panel().child(card(card_bg).flex().child(self.render_center(window, cx))),
            )
            .child(
                resizable_panel()
                    .visible(bottom_view.is_some())
                    .size(px(BOTTOM_HEIGHT))
                    .size_range(px(60.)..px(2000.))
                    .child(
                        div()
                            .size_full()
                            .pt(px(CARD_GAP))
                            .child(card(card_bg).children(bottom_view)),
                    ),
            );
        let middle = div().size_full().p(px(CARD_GAP)).child(middle);
        h_resizable("ws-columns")
            .with_handle_appearance(no_hairline())
            .child(
                resizable_panel()
                    .visible(left.is_some())
                    .size(px(LEFT_WIDTH))
                    .size_range(px(120.)..px(1200.))
                    .child(div().size_full().children(left)),
            )
            .child(resizable_panel().child(middle))
            .child(
                resizable_panel()
                    .size(px(RIGHT_WIDTH))
                    .size_range(px(HUB_WIDTH)..px(1200.))
                    .child(right_col),
            )
    }
}

/// A floating pane on the translucent outer layer (Zen-style).
fn card(bg: gpui_kit::Hsla) -> gpui_kit::Div {
    div().size_full().rounded_lg().bg(bg).shadow_md()
}

/// Dividers stay draggable but draw nothing: the gaps between cards already separate them.
fn no_hairline() -> gpui_kit::base::ResizeHandleRenderer {
    Rc::new(|_, _, _| Some(div().into_any_element()))
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.first_frame_logged {
            self.first_frame_logged = true;
            let start = self.start;
            window.on_next_frame(move |_, _| {
                log::info!("perf first_frame_ms={}", start.elapsed().as_millis());
            });
        }
        let theme = cx.theme();
        let fg = theme.foreground;
        let overlay = self.slots.get(&Slot::Overlay).cloned();
        let top = self.render_columns(window, cx);
        v_flex()
            .id("workspace")
            .key_context("Workspace")
            .track_focus(&self.focus)
            .size_full()
            .text_color(fg)
            .on_action(cx.listener(|ws, _: &commands::OpenFolder, window, cx| {
                ws.open_folder_dialog(window, cx);
            }))
            .on_action(cx.listener(|ws, _: &commands::Save, window, cx| ws.save_active(window, cx)))
            .on_action(
                cx.listener(|ws, _: &commands::CloseTab, window, cx| ws.close_active(window, cx)),
            )
            .on_action(cx.listener(|ws, _: &commands::NextTab, window, cx| {
                ws.cycle_tab(true, window, cx);
            }))
            .on_action(cx.listener(|ws, _: &commands::PreviousTab, window, cx| {
                ws.cycle_tab(false, window, cx);
            }))
            .on_action(
                cx.listener(|ws, _: &commands::ReopenTab, window, cx| ws.reopen_tab(window, cx)),
            )
            .on_action(
                cx.listener(|ws, _: &commands::SaveAll, window, cx| ws.save_dirty(window, cx)),
            )
            .on_action(cx.listener(|ws, _: &commands::Back, window, cx| ws.back(window, cx)))
            .on_action(cx.listener(|ws, _: &commands::Forward, window, cx| ws.forward(window, cx)))
            .on_action(cx.listener(|ws, _: &commands::ZoomIn, window, cx| {
                ws.set_zoom(ws.session.zoom + ZOOM_STEP, window, cx);
            }))
            .on_action(cx.listener(|ws, _: &commands::ZoomOut, window, cx| {
                ws.set_zoom(ws.session.zoom - ZOOM_STEP, window, cx);
            }))
            .on_action(cx.listener(|ws, _: &commands::ResetZoom, window, cx| {
                ws.set_zoom(1.0, window, cx);
            }))
            .on_action(cx.listener(|ws, _: &commands::ShowExtensions, window, cx| {
                ws.show_extensions(window, cx);
            }))
            .on_action(cx.listener(|ws, _: &commands::OpenSettings, window, cx| {
                ws.show_settings(window, cx);
            }))
            .on_action(cx.listener(|ws, _: &commands::CycleTheme, window, cx| {
                ws.cycle_theme(window, cx);
            }))
            .child(div().flex_1().min_h_0().child(top))
            .child(self.render_status(cx))
            .children(overlay)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn absolute_folds_parent_dirs() {
        assert_eq!(
            absolute(PathBuf::from("/a/app/../demo/./X")),
            PathBuf::from("/a/demo/X")
        );
        assert!(absolute(PathBuf::from("../demo")).is_absolute());
    }
}
