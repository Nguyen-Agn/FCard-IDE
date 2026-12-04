//! A child process on a PTY with its terminal grid (design 7.6, V10). No GPUI.
//!
//! The child runs in its own session and process group; signals go to the whole group.
//! Dropping a [`Pty`] closes the master (the kernel then hangs the child up) and SIGHUPs the group.

use rustix::process::{Pid, Signal, kill_process_group, test_kill_process_group};
use std::{
    borrow::Cow,
    collections::HashMap,
    ffi::OsString,
    fs::File,
    io::{self, Read as _},
    path::PathBuf,
    sync::{
        Arc, Mutex, OnceLock, PoisonError,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::Duration,
};

use alacritty_terminal::{
    event::{Event, EventListener, WindowSize},
    event_loop::{EventLoop, EventLoopSender, Msg},
    grid::{Dimensions, Indexed, Scroll},
    index::{Column, Line, Point, Side},
    selection::{Selection, SelectionType},
    sync::FairMutex,
    term::{
        Config, Term, TermMode,
        cell::{Cell as AlacCell, Flags},
    },
    tty,
    vte::ansi::{Color, CursorShape as VteShape, Processor},
};
use async_channel::{Receiver, Sender};

use crate::screen::{Cell, Cursor, CursorShape, Hue, Snapshot, Style, group_runs};

/// Tail drain: this many empty reads, this far apart, end it.
const TAIL_RETRIES: u32 = 5;
const TAIL_WAIT: Duration = Duration::from_millis(10);

/// Grace period between the polite signal and SIGKILL.
const KILL_AFTER: Duration = Duration::from_secs(3);

pub struct PtyConfig {
    pub program: OsString,
    pub args: Vec<OsString>,
    pub cwd: PathBuf,
    pub env: Vec<(OsString, OsString)>,
    /// Lines kept above the screen.
    pub scrollback: usize,
    pub cols: u16,
    pub lines: u16,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PtyEvent {
    /// New output; coalesced (at most one pending).
    Wakeup,
    Title(String),
    Bell,
    /// Exit code; `None` when killed by a signal.
    Exit(Option<i32>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectKind {
    Simple,
    Word,
    Line,
}

/// A finished child: exit code, `None` when killed by a signal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Exited(pub Option<i32>);

#[derive(Default)]
struct Exit(Mutex<Option<Exited>>);

impl Exit {
    fn get(&self) -> Option<Exited> {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Record the first exit only.
    fn finish(&self, code: Option<i32>, tx: &Sender<PtyEvent>) {
        let mut g = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if g.is_none() {
            *g = Some(Exited(code));
            drop(g);
            tx.try_send(PtyEvent::Exit(code)).ok();
        }
    }
}

/// Receives the emulator's events on the reader thread.
#[derive(Clone)]
struct Proxy {
    tx: Sender<PtyEvent>,
    wake: Arc<AtomicBool>,
    writer: Arc<OnceLock<EventLoopSender>>,
    exit: Arc<Exit>,
}

impl EventListener for Proxy {
    fn send_event(&self, event: Event) {
        let sent = match event {
            // One pending Wakeup is enough: output floods do not flood the channel.
            Event::Wakeup => {
                if self.wake.swap(true, Ordering::SeqCst) {
                    return;
                }
                self.tx.try_send(PtyEvent::Wakeup)
            }
            Event::Title(t) => self.tx.try_send(PtyEvent::Title(t)),
            Event::Bell => self.tx.try_send(PtyEvent::Bell),
            // Answers to queries from the program (cursor position, device attributes).
            Event::PtyWrite(s) => {
                if let Some(w) = self.writer.get() {
                    w.send(Msg::Input(Cow::Owned(s.into_bytes()))).ok();
                }
                Ok(())
            }
            Event::ChildExit(st) => {
                self.exit.finish(st.code(), &self.tx);
                Ok(())
            }
            Event::Exit => {
                self.exit.finish(None, &self.tx);
                Ok(())
            }
            _ => Ok(()),
        };
        sent.ok();
    }
}

/// Output notifications of one [`Pty`].
pub struct Events {
    rx: Receiver<PtyEvent>,
    wake: Arc<AtomicBool>,
}

impl Events {
    /// Wait for events and take everything queued; `None` when the PTY is gone.
    pub async fn next(&self) -> Option<Vec<PtyEvent>> {
        let first = self.rx.recv().await.ok()?;
        self.wake.store(false, Ordering::SeqCst);
        let mut all = vec![first];
        while let Ok(e) = self.rx.try_recv() {
            all.push(e);
        }
        Some(all)
    }
}

struct Size {
    cols: usize,
    lines: usize,
}

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.lines
    }
    fn screen_lines(&self) -> usize {
        self.lines
    }
    fn columns(&self) -> usize {
        self.cols
    }
}

pub struct Pty {
    term: Arc<FairMutex<Term<Proxy>>>,
    tx: EventLoopSender,
    pid: u32,
    exit: Arc<Exit>,
}

fn window_size(cols: u16, lines: u16, cw: u16, ch: u16) -> WindowSize {
    WindowSize {
        num_lines: lines,
        num_cols: cols,
        cell_width: cw,
        cell_height: ch,
    }
}

fn lossy(s: &std::ffi::OsStr) -> String {
    s.to_string_lossy().into_owned()
}

impl Pty {
    pub fn spawn(cfg: PtyConfig) -> io::Result<(Pty, Events)> {
        let (tx, rx) = async_channel::unbounded();
        let wake = Arc::new(AtomicBool::new(false));
        let exit = Arc::new(Exit::default());
        let proxy = Proxy {
            tx,
            wake: wake.clone(),
            writer: Arc::new(OnceLock::new()),
            exit: exit.clone(),
        };
        let (cols, lines) = (cfg.cols.max(2), cfg.lines.max(1));
        let size = Size {
            cols: usize::from(cols),
            lines: usize::from(lines),
        };
        let config = Config {
            scrolling_history: cfg.scrollback,
            ..Config::default()
        };
        let term = Arc::new(FairMutex::new(Term::new(config, &size, proxy.clone())));
        let mut env: HashMap<String, String> = HashMap::from([
            ("TERM".into(), "xterm-256color".into()),
            ("COLORTERM".into(), "truecolor".into()),
        ]);
        env.extend(cfg.env.iter().map(|(k, v)| (lossy(k), lossy(v))));
        let opts = tty::Options {
            shell: Some(tty::Shell::new(
                lossy(&cfg.program),
                cfg.args.iter().map(|a| lossy(a)).collect(),
            )),
            working_directory: Some(cfg.cwd),
            drain_on_exit: true,
            env,
        };
        let pty = tty::new(&opts, window_size(cols, lines, 8, 16), 0)?;
        let pid = pty.child().id();
        let pty_master = pty.file().try_clone()?;
        let event_loop = EventLoop::new(term.clone(), proxy.clone(), pty, true, false)?;
        let sender = event_loop.channel();
        proxy.writer.set(sender.clone()).ok();
        let tail = pty_master;
        let reader = event_loop.spawn();
        let (term2, proxy2) = (term.clone(), proxy.clone());
        thread::spawn(move || {
            reader.join().ok();
            drain_tail(tail, &term2, &proxy2);
        });
        let events = Events { rx, wake };
        Ok((
            Pty {
                term,
                tx: sender,
                pid,
                exit,
            },
            events,
        ))
    }

    pub fn pid(&self) -> u32 {
        self.pid
    }

    /// `None` while running; `Some` once the child has exited.
    pub fn exit_status(&self) -> Option<Exited> {
        self.exit.get()
    }

    pub fn write(&self, bytes: Vec<u8>) {
        if !bytes.is_empty() {
            self.tx.send(Msg::Input(Cow::Owned(bytes))).ok();
        }
    }

    pub fn resize(&self, cols: u16, lines: u16, cell_w: u16, cell_h: u16) {
        let (cols, lines) = (cols.max(2), lines.max(1));
        {
            let mut term = self.term.lock();
            if term.columns() == usize::from(cols) && term.screen_lines() == usize::from(lines) {
                return;
            }
            term.resize(Size {
                cols: usize::from(cols),
                lines: usize::from(lines),
            });
        }
        self.tx
            .send(Msg::Resize(window_size(cols, lines, cell_w, cell_h)))
            .ok();
    }

    /// Scroll the view by `lines` (positive = towards older output).
    pub fn scroll(&self, lines: i32) {
        self.term.lock().scroll_display(Scroll::Delta(lines));
    }

    pub fn scroll_to_bottom(&self) {
        self.term.lock().scroll_display(Scroll::Bottom);
    }

    /// `(application cursor keys, bracketed paste)` as the program set them.
    pub fn modes(&self) -> (bool, bool) {
        let m = *self.term.lock().mode();
        (
            m.contains(TermMode::APP_CURSOR),
            m.contains(TermMode::BRACKETED_PASTE),
        )
    }

    /// Lock the grid briefly and copy what is visible into plain data.
    pub fn snapshot(&self) -> Snapshot {
        capture(&self.term.lock())
    }

    /// The text of visible row `row` and the byte offset of column `col` in it.
    pub fn line_at(&self, row: usize, col: usize) -> Option<(String, usize)> {
        let term = self.term.lock();
        let offset = term.grid().display_offset();
        let (mut text, mut at) = (String::new(), None);
        for i in term.grid().display_iter() {
            if view_row(i.point.line, offset) != Some(row)
                || i.flags.contains(Flags::WIDE_CHAR_SPACER)
            {
                continue;
            }
            if i.point.column.0 == col {
                at = Some(text.len());
            }
            text.push(i.c);
        }
        at.map(|at| (text, at))
    }

    fn point(term: &Term<Proxy>, row: usize, col: usize) -> Point {
        let offset = i32::try_from(term.grid().display_offset()).unwrap_or(0);
        let row = i32::try_from(row).unwrap_or(0);
        Point::new(Line(row - offset), Column(col))
    }

    pub fn select_start(&self, row: usize, col: usize, right: bool, kind: SelectKind) {
        let mut term = self.term.lock();
        let ty = match kind {
            SelectKind::Simple => SelectionType::Simple,
            SelectKind::Word => SelectionType::Semantic,
            SelectKind::Line => SelectionType::Lines,
        };
        let p = Self::point(&term, row, col);
        term.selection = Some(Selection::new(ty, p, side(right)));
    }

    pub fn select_update(&self, row: usize, col: usize, right: bool) {
        let mut term = self.term.lock();
        let p = Self::point(&term, row, col);
        if let Some(s) = term.selection.as_mut() {
            s.update(p, side(right));
        }
    }

    pub fn clear_selection(&self) {
        self.term.lock().selection = None;
    }

    pub fn selection_text(&self) -> Option<String> {
        self.term
            .lock()
            .selection_to_string()
            .filter(|s| !s.is_empty())
    }

    /// SIGTERM to the process group, SIGKILL 3 s later if it is still there.
    pub fn stop(&self) {
        signal_then_kill(self.pid, Signal::TERM);
    }
}

impl Drop for Pty {
    fn drop(&mut self) {
        // The reader thread drops the master; the kernel hangs up the session too.
        self.tx.send(Msg::Shutdown).ok();
        signal_then_kill(self.pid, Signal::HUP);
    }
}

fn side(right: bool) -> Side {
    if right { Side::Right } else { Side::Left }
}

fn view_row(line: Line, offset: usize) -> Option<usize> {
    usize::try_from(line.0.checked_add(i32::try_from(offset).ok()?)?).ok()
}

fn style_of(fg: Color, bg: Color, flags: Flags, selected: bool) -> Style {
    Style {
        fg: hue(fg),
        bg: hue(bg),
        bold: flags.intersects(Flags::BOLD),
        italic: flags.contains(Flags::ITALIC),
        underline: flags.intersects(Flags::ALL_UNDERLINES),
        strike: flags.contains(Flags::STRIKEOUT),
        dim: flags.contains(Flags::DIM),
        inverse: flags.contains(Flags::INVERSE),
        selected,
    }
}

fn hue(c: Color) -> Hue {
    match c {
        Color::Spec(rgb) => Hue::Rgb(rgb.r, rgb.g, rgb.b),
        Color::Indexed(i) => Hue::Indexed(i),
        Color::Named(n) => match n as usize {
            i @ 0..=15 => Hue::Indexed(u8::try_from(i).unwrap_or(7)),
            // Dim variants (DimBlack..DimWhite).
            i @ 259..=266 => Hue::Indexed(u8::try_from(i - 259).unwrap_or(7)),
            _ => Hue::Default,
        },
    }
}

fn group(pid: u32) -> Option<Pid> {
    Pid::from_raw(i32::try_from(pid).ok()?)
}

fn signal_group(pid: u32, sig: Signal) -> bool {
    group(pid).is_some_and(|g| kill_process_group(g, sig).is_ok())
}

/// Does any process of the group `pid` still exist?
pub fn group_alive(pid: u32) -> bool {
    group(pid).is_some_and(|g| test_kill_process_group(g).is_ok())
}

fn signal_then_kill(pid: u32, sig: Signal) {
    thread::spawn(move || {
        if !signal_group(pid, sig) {
            return;
        }
        // A timer on this helper thread only; `recv_timeout` on a channel nobody sends on.
        let (_keep, never) = mpsc::channel::<()>();
        never.recv_timeout(KILL_AFTER).ok();
        signal_group(pid, Signal::KILL);
    });
}

/// One visible grid cell as plain data; `None` for the second half of a wide char.
fn to_cell(i: &Indexed<&AlacCell>, offset: usize, selected: bool) -> Option<Cell> {
    let flags = i.flags;
    if flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
        return None;
    }
    let hidden = flags.contains(Flags::HIDDEN);
    Some(Cell {
        row: view_row(i.point.line, offset)?,
        col: i.point.column.0,
        ch: if hidden { ' ' } else { i.c },
        style: style_of(i.fg, i.bg, flags, selected),
        wide: flags.contains(Flags::WIDE_CHAR),
    })
}

fn capture(term: &Term<Proxy>) -> Snapshot {
    let content = term.renderable_content();
    let offset = content.display_offset;
    let cur = content.cursor;
    let mut cells = Vec::with_capacity(term.columns() * term.screen_lines());
    let mut cursor_ch = ' ';
    for i in content.display_iter {
        let selected = content.selection.is_some_and(|s| s.contains(i.point));
        if i.point == cur.point {
            cursor_ch = i.c;
        }
        cells.extend(to_cell(&i, offset, selected));
    }
    let shown = content.mode.contains(TermMode::SHOW_CURSOR) && cur.shape != VteShape::Hidden;
    let cursor = view_row(cur.point.line, offset)
        .filter(|_| shown)
        .map(|row| Cursor {
            row,
            col: cur.point.column.0,
            ch: cursor_ch,
            shape: match cur.shape {
                VteShape::Underline => CursorShape::Underline,
                VteShape::Beam => CursorShape::Beam,
                _ => CursorShape::Block,
            },
        });
    Snapshot {
        rows: group_runs(cells, term.screen_lines()),
        cursor,
        display_offset: offset,
        app_cursor: content.mode.contains(TermMode::APP_CURSOR),
        bracketed_paste: content.mode.contains(TermMode::BRACKETED_PASTE),
        alt_screen: content.mode.contains(TermMode::ALT_SCREEN),
    }
}

/// `alacritty_terminal` drains the master once (64 KB) when the child exits, and on Linux a
/// read right after the hangup can fail with EIO while the last output is still on its way from
/// the tty buffer. Read the rest through a duplicate of the master (still open, non-blocking)
/// once the reader thread is gone, retrying briefly.
fn drain_tail(mut master: File, term: &FairMutex<Term<Proxy>>, proxy: &Proxy) {
    let mut parser: Processor = Processor::default();
    let mut buf = [0u8; 16384];
    let (_keep, never) = mpsc::channel::<()>();
    let mut idle = 0;
    let mut any = false;
    while idle < TAIL_RETRIES {
        match master.read(&mut buf) {
            Ok(n) if n > 0 => {
                idle = 0;
                any = true;
                parser.advance(&mut *term.lock(), buf.get(..n).unwrap_or_default());
            }
            _ => {
                idle += 1;
                never.recv_timeout(TAIL_WAIT).ok();
            }
        }
    }
    if any {
        proxy.send_event(Event::Wakeup);
    }
}
