//! The terminal panel: tabs, sessions, input, mouse, the `TaskHost` state (design 7.6).

use std::{cell::Cell, ffi::OsString, path::PathBuf, rc::Rc, time::Duration};

use fcard_core::{Location, ROW_REM, TaskId, TaskSpec, TaskState, Workspace, WorkspaceEvent};
use fcard_io::pty::{Events, Pty, PtyConfig, PtyEvent, SelectKind};
use fcard_logic::stacktrace::{self, Frame};
use gpui_kit::{
    App, AppContext as _, ClipboardItem, Context, Entity, FocusHandle, Global,
    InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent,
    ParentElement as _, Render, ScrollDelta, ScrollEvent, StatefulInteractiveElement as _,
    Styled as _, Task, Window, canvas,
    component::{ActiveTheme as _, h_flex, v_flex},
    div, px, rems,
};

use crate::{
    keys::{self, Mods},
    paint::{self, Metrics},
};

/// The one terminal panel of the app.
pub struct Handle(pub Entity<Terminals>);
impl Global for Handle {}

struct Session {
    id: TaskId,
    title: String,
    task: bool,
    pty: Rc<Pty>,
    selecting: bool,
    _pump: Task<()>,
}

pub struct Terminals {
    sessions: Vec<Session>,
    active: usize,
    next_id: TaskId,
    pub focus: FocusHandle,
    pub scrollback: usize,
    exclude: Vec<String>,
    /// Project folder the last shell was opened for.
    root: Option<PathBuf>,
    metrics: Rc<Cell<Option<Metrics>>>,
    scroll_px: f32,
}

fn shell() -> OsString {
    std::env::var_os("SHELL")
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "/bin/sh".into())
}

fn mods(m: gpui_kit::Modifiers) -> Mods {
    Mods {
        ctrl: m.control,
        alt: m.alt,
        shift: m.shift,
    }
}

impl Terminals {
    pub fn new(scrollback: usize, exclude: Vec<String>, cx: &mut Context<Self>) -> Self {
        Self {
            sessions: Vec::new(),
            active: 0,
            next_id: 1,
            focus: cx.focus_handle(),
            scrollback,
            exclude,
            root: None,
            metrics: Rc::new(Cell::new(None)),
            scroll_px: 0.0,
        }
    }

    /// Open a shell in each newly opened project; follow the scrollback setting. Older tabs stay:
    /// closing them would kill whatever runs there.
    pub fn on_workspace(&mut self, ev: &WorkspaceEvent, cx: &mut Context<Self>) {
        match ev {
            WorkspaceEvent::ProjectOpened { root }
                if self.sessions.is_empty() || self.root.as_ref() != Some(root) =>
            {
                self.root = Some(root.clone());
                self.open_shell(cx).ok();
            }
            WorkspaceEvent::SettingsChanged(s) => self.scrollback = crate::scrollback(s),
            _ => {}
        }
    }

    pub fn is_empty(&self) -> bool {
        self.sessions.is_empty()
    }

    /// A shell in the project root.
    pub fn open_shell(&mut self, cx: &mut Context<Self>) -> anyhow::Result<TaskId> {
        let cwd = Workspace::global(cx)
            .read(cx)
            .root()
            .map_or_else(PathBuf::new, std::path::Path::to_path_buf);
        let program = shell();
        let title = std::path::Path::new(&program)
            .file_name()
            .map_or_else(|| "shell".into(), |n| n.to_string_lossy().into_owned());
        let spec = TaskSpec {
            title,
            program,
            args: vec![],
            cwd,
            env: vec![],
            reuse: false,
        };
        self.open(spec, false, cx)
    }

    /// Start `spec` in a tab; with `reuse`, a finished task terminal of the same title is replaced.
    pub fn open(
        &mut self,
        spec: TaskSpec,
        task: bool,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<TaskId> {
        let (pty, events) = Pty::spawn(PtyConfig {
            program: spec.program,
            args: spec.args,
            cwd: spec.cwd,
            env: spec.env,
            scrollback: self.scrollback,
            cols: 80,
            lines: 24,
        })?;
        let id = self.next_id;
        self.next_id += 1;
        let session = Session {
            id,
            title: spec.title.clone(),
            task,
            pty: Rc::new(pty),
            selecting: false,
            _pump: Self::pump(id, events, cx),
        };
        let reuse_at = self.sessions.iter().position(|s| {
            spec.reuse && s.task && s.title == spec.title && s.pty.exit_status().is_some()
        });
        self.active = if let Some(at) = reuse_at {
            self.sessions.remove(at);
            self.sessions.insert(at, session);
            at
        } else {
            self.sessions.push(session);
            self.sessions.len() - 1
        };
        cx.notify();
        Ok(id)
    }

    /// Forward PTY events; redraws are capped at ~60 Hz (P8): everything that arrives
    /// during the 16 ms pause is taken in one batch.
    fn pump(id: TaskId, events: Events, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            while let Some(batch) = events.next().await
                && this.update(cx, |t, cx| t.on_events(id, &batch, cx)).is_ok()
            {
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
            }
        })
    }

    fn on_events(&mut self, id: TaskId, batch: &[PtyEvent], cx: &mut Context<Self>) {
        let exited = batch.iter().any(|e| matches!(e, PtyEvent::Exit(_)));
        // A shell that ended (`exit`, Ctrl+D) closes its tab; a task keeps its output.
        if exited && self.sessions.iter().any(|s| s.id == id && !s.task) {
            self.close(id, cx);
        }
        cx.notify();
    }

    pub fn close(&mut self, id: TaskId, cx: &mut Context<Self>) {
        self.sessions.retain(|s| s.id != id);
        self.active = self.active.min(self.sessions.len().saturating_sub(1));
        cx.notify();
    }

    pub fn state(&self, id: TaskId) -> TaskState {
        match self.sessions.iter().find(|s| s.id == id) {
            None => TaskState::Gone,
            Some(s) => s
                .pty
                .exit_status()
                .map_or(TaskState::Running, |e| TaskState::Exited(e.0)),
        }
    }

    pub fn stop(&self, id: TaskId) {
        if let Some(s) = self.sessions.iter().find(|s| s.id == id) {
            s.pty.stop();
        }
    }

    fn current(&self) -> Option<&Session> {
        self.sessions.get(self.active)
    }

    /// Typed key while the panel has focus (called from the keystroke interceptor).
    pub fn key_down(
        &mut self,
        key: &str,
        key_char: Option<&str>,
        m: Mods,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(s) = self.current() else {
            return false;
        };
        let (app_cursor, _) = s.pty.modes();
        let Some(bytes) = keys::key_bytes(key, key_char, m, app_cursor) else {
            return false;
        };
        s.pty.clear_selection();
        s.pty.scroll_to_bottom();
        s.pty.write(bytes);
        cx.notify();
        true
    }

    pub fn copy(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = self.current().and_then(|s| s.pty.selection_text()) {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    pub fn paste(&mut self, cx: &mut Context<Self>) {
        let (Some(s), Some(text)) = (
            self.current(),
            cx.read_from_clipboard().and_then(|c| c.text()),
        ) else {
            return;
        };
        let (_, bracketed) = s.pty.modes();
        s.pty.scroll_to_bottom();
        s.pty.write(keys::paste_bytes(&text, bracketed));
    }

    /// Grid cell under a window position: `(row, col, right half)`.
    fn cell_at(&self, pos: gpui_kit::Point<gpui_kit::Pixels>) -> Option<(usize, usize, bool)> {
        let m = self.metrics.get()?;
        let x = f32::from(pos.x - m.origin.x).max(0.0) / f32::from(m.cw);
        let y = f32::from(pos.y - m.origin.y).max(0.0) / f32::from(m.ch);
        // Truncation to the cell index is the point.
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "non-negative cell index"
        )]
        let (col, row) = (x as usize, y as usize);
        Some((
            row.min(m.lines.saturating_sub(1)),
            col.min(m.cols.saturating_sub(1)),
            x.fract() >= 0.5,
        ))
    }

    fn mouse_down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        let Some((row, col, right)) = self.cell_at(e.position) else {
            return;
        };
        if e.modifiers.control {
            self.click_link(row, col, window, cx);
            return;
        }
        let kind = match e.click_count {
            1 => SelectKind::Simple,
            2 => SelectKind::Word,
            _ => SelectKind::Line,
        };
        if let Some(s) = self.sessions.get_mut(self.active) {
            s.pty.select_start(row, col, right, kind);
            s.selecting = true;
        }
        cx.notify();
    }

    fn mouse_move(&mut self, e: &MouseMoveEvent, cx: &mut Context<Self>) {
        let at = self.cell_at(e.position);
        if let (Some(s), Some((row, col, right))) = (self.current(), at)
            && s.selecting
        {
            s.pty.select_update(row, col, right);
            cx.notify();
        }
    }

    fn wheel(&mut self, e: &ScrollEvent, cx: &mut Context<Self>) {
        let (Some(m), Some(pty)) = (self.metrics.get(), self.current().map(|s| s.pty.clone()))
        else {
            return;
        };
        let ch = f32::from(m.ch);
        self.scroll_px += match e.delta {
            ScrollDelta::Pixels(p) => f32::from(p.y),
            ScrollDelta::Lines(l) => l.y * ch,
        };
        // Whole lines only; the rest waits for the next event.
        let lines = (self.scroll_px / ch).trunc();
        self.scroll_px -= lines * ch;
        #[expect(clippy::cast_possible_truncation, reason = "a few lines per event")]
        let lines = lines as i32;
        if lines != 0 {
            pty.scroll(lines);
            cx.notify();
        }
    }

    /// Ctrl+click on a stack-trace or compiler-error line opens that location.
    fn click_link(&mut self, row: usize, col: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some((text, at)) = self.current().and_then(|s| s.pty.line_at(row, col)) else {
            return;
        };
        let Some(frame) = stacktrace::find_at(&text, at) else {
            return;
        };
        let ws = Workspace::global(cx);
        let Some(root) = ws.read(cx).root().map(std::path::Path::to_path_buf) else {
            return;
        };
        let exclude = self.exclude.clone();
        let line = frame.line.saturating_sub(1);
        let found = cx.background_spawn(async move { resolve(&frame, &root, &exclude) });
        cx.spawn_in(window, async move |_, cx| {
            if let Some(path) = found.await {
                open_at(&ws, path, line, cx);
            }
        })
        .detach();
    }

    fn tabs(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (fg, muted, active_bg, bar_bg) = (
            theme.foreground,
            theme.muted_foreground,
            theme.tab_active,
            theme.tab_bar,
        );
        let tabs = self.sessions.iter().enumerate().map(|(ix, s)| {
            let id = s.id;
            let label = match s.pty.exit_status() {
                Some(e) if s.task => format!(
                    "{} (exit {})",
                    s.title,
                    e.0.map_or("signal".into(), |c| c.to_string())
                ),
                _ => s.title.clone(),
            };
            h_flex()
                .id(("term-tab", ix))
                .gap_1()
                .px_2()
                .items_center()
                .text_color(if ix == self.active { fg } else { muted })
                .when_active(ix == self.active, active_bg)
                .child(label)
                .child(
                    div()
                        .id(("term-close", ix))
                        .child("×")
                        .on_click(cx.listener(move |t, _, _, cx| t.close(id, cx))),
                )
                .on_click(cx.listener(move |t, _, window, cx| {
                    t.active = ix;
                    window.focus(&t.focus, cx);
                    cx.notify();
                }))
        });
        h_flex()
            .flex_none()
            .h(rems(ROW_REM))
            .bg(bar_bg)
            .children(tabs)
            .child(
                div()
                    .id("term-new")
                    .px_2()
                    .text_color(muted)
                    .child("+")
                    .on_click(cx.listener(|t, _, window, cx| {
                        if let Err(e) = t.open_shell(cx) {
                            log::warn!("cannot start a terminal: {e}");
                        }
                        window.focus(&t.focus, cx);
                    })),
            )
    }
}

fn open_at(
    ws: &Entity<Workspace>,
    path: PathBuf,
    line: u32,
    cx: &mut gpui_kit::AsyncWindowContext,
) {
    cx.update(|window, cx| {
        ws.update(cx, |ws, cx| {
            ws.open_location(&Location::line(path, line), true, window, cx);
        });
    })
    .ok();
}

/// Background: the file a frame points to.
fn resolve(frame: &Frame, root: &std::path::Path, exclude: &[String]) -> Option<PathBuf> {
    match &frame.class {
        None => {
            let p = PathBuf::from(&frame.file);
            fcard_io::fs::stamp(&p).ok().map(|_| p)
        }
        Some(class) => {
            let mut parts: Vec<&str> = class.split('.').collect();
            parts.pop();
            let suffix: PathBuf = parts.iter().collect::<PathBuf>().join(&frame.file);
            fcard_io::find::find_suffix(root, &suffix, exclude)
        }
    }
}

trait WhenActive: Sized {
    fn when_active(self, on: bool, bg: gpui_kit::Hsla) -> Self;
}
impl<T: gpui_kit::Styled> WhenActive for T {
    fn when_active(self, on: bool, bg: gpui_kit::Hsla) -> Self {
        if on { self.bg(bg) } else { self }
    }
}

impl Render for Terminals {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (bg, muted) = (cx.theme().background, cx.theme().muted_foreground);
        let focused = self.focus.is_focused(window);
        let body = if let Some(s) = self.current() {
            let (pty, metrics) = (s.pty.clone(), self.metrics.clone());
            let pty2 = pty.clone();
            // 8px inset: the canvas bounds (so cols/rows and mouse origin) exclude it.
            div().size_full().p(px(8.)).child(
                canvas(
                    move |bounds, window, cx| paint::prepaint(bounds, &pty, &metrics, window, cx),
                    move |bounds, (), window, cx| paint::paint(bounds, &pty2, focused, window, cx),
                )
                .size_full(),
            )
        } else {
            div()
                .p_2()
                .text_color(muted)
                .child("No terminal. Press Ctrl+Shift+` to open one.")
        };
        v_flex()
            .size_full()
            .bg(bg)
            .key_context("Terminal")
            .track_focus(&self.focus)
            .child(self.tabs(cx))
            .child(
                div()
                    .id("term-body")
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .on_mouse_down(MouseButton::Left, cx.listener(Terminals::mouse_down))
                    .on_mouse_move(cx.listener(|t, e, _, cx| t.mouse_move(e, cx)))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|t, _, _, _| {
                            if let Some(s) = t.sessions.get_mut(t.active) {
                                s.selecting = false;
                            }
                        }),
                    )
                    .on_scroll(cx.listener(|t, e, _, cx| t.wheel(e, cx)))
                    .child(body),
            )
    }
}

/// Is `cx`'s focused element the terminal panel?
pub fn focused_panel(window: &Window, cx: &App) -> Option<Entity<Terminals>> {
    let view = cx.try_global::<Handle>()?.0.clone();
    view.read(cx).focus.is_focused(window).then_some(view)
}

pub fn mods_of(m: gpui_kit::Modifiers) -> Mods {
    mods(m)
}
