//! M2 core: outline service, visible-lines folding, symbol locations, K1 (no provider).
#![expect(
    clippy::expect_used,
    reason = "test fixture helpers; failing loudly is the point"
)]

use std::{
    cell::RefCell,
    fmt::Write as _,
    ops::RangeInclusive,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use fcard_core::{
    Boot, Extra, ExtraHost, Location, StructureProvider, Workspace, WorkspaceEvent, open_workspace,
};
use fcard_logic::{
    config::{Session, Settings},
    outline::{Outline, Symbol, SymbolKind, TypeView},
};
use gpui_kit::{
    AnyWindowHandle, App, AppContext, Entity, TestAppContext, Window, component::input::Position,
    test::TestWindowExt,
};

/// Every line starting with "fn " opens a symbol that lasts until the next one.
struct Fake(Arc<AtomicUsize>);

impl StructureProvider for Fake {
    fn handles(&self, path: &Path) -> bool {
        path.extension().is_some_and(|e| e == "txt")
    }

    fn outline(&self, text: &str, version: u64) -> Outline {
        self.0.fetch_add(1, Ordering::SeqCst);
        let mut at = 0usize;
        let mut starts = Vec::new();
        for (line, l) in text.split_inclusive('\n').enumerate() {
            if let Some(name) = l.strip_prefix("fn ") {
                starts.push((line, at, name.trim().to_owned()));
            }
            at += l.len();
        }
        let total = text.split_inclusive('\n').count();
        let ends = starts
            .iter()
            .skip(1)
            .map(|s| (s.0, s.1))
            .chain([(total, text.len())]);
        let symbols = starts
            .iter()
            .zip(ends)
            .map(|((line, byte, name), (next_line, next_byte))| Symbol {
                name: name.clone(),
                kind: SymbolKind::Method,
                detail: String::new(),
                key: name.clone(),
                is_static: false,
                range: *byte..next_byte,
                name_range: *byte..*byte,
                lines: u32::try_from(*line).unwrap_or(0)
                    ..=u32::try_from(next_line.saturating_sub(1)).unwrap_or(0),
                children: Vec::new(),
            })
            .collect();
        Outline {
            symbols,
            version,
            has_errors: false,
        }
    }

    fn type_view(&self, _: &str, _: &Outline, _: &[String]) -> Option<TypeView> {
        None
    }
}

type Events = Rc<RefCell<Vec<String>>>;

struct Lang {
    calls: Arc<AtomicUsize>,
    events: Events,
}

impl Extra for Lang {
    fn id(&self) -> &'static str {
        "lang"
    }
    fn activate(&self, host: &mut ExtraHost, _: &mut App) -> anyhow::Result<()> {
        host.structure_provider(Arc::new(Fake(self.calls.clone())));
        let events = self.events.clone();
        host.on_event(move |ev, _, _| {
            let line = match ev {
                WorkspaceEvent::OutlineChanged(_) => "outline".to_owned(),
                WorkspaceEvent::LocationChanged(Location {
                    symbol: Some(s), ..
                }) => format!("symbol {}", s.join("/")),
                _ => return,
            };
            events.borrow_mut().push(line);
        });
        Ok(())
    }
}

struct Fx {
    window: AnyWindowHandle,
    ws: Entity<Workspace>,
    dir: tempfile::TempDir,
    calls: Arc<AtomicUsize>,
    events: Events,
}

fn fixture(cx: &mut TestAppContext, settings: Settings) -> Fx {
    let dir = tempfile::tempdir().expect("tempdir");
    let (calls, events) = (Arc::new(AtomicUsize::new(0)), Events::default());
    let extra = Lang {
        calls: calls.clone(),
        events: events.clone(),
    };
    let boot = Boot {
        settings,
        session: Session::default(),
        notices: Vec::new(),
        extras: vec![Box::new(extra)],
        open: None,
        start: Instant::now(),
        config_dir: dir.path().join("config"),
        persist: false,
    };
    cx.update(gpui_kit::init);
    let (window, ws) = cx.update(|cx| open_workspace(cx, boot).expect("window"));
    Fx {
        window,
        ws,
        dir,
        calls,
        events,
    }
}

fn with_ws<R>(
    f: &Fx,
    cx: &mut TestAppContext,
    run: impl FnOnce(&mut Workspace, &mut Window, &mut gpui_kit::Context<Workspace>) -> R,
) -> R {
    cx.update_window(f.window, |_, window, cx| {
        f.ws.update(cx, |ws, cx| run(ws, window, cx))
    })
    .expect("window")
}

fn settle(cx: &mut TestAppContext) {
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(400));
    cx.run_until_parked();
}

fn open(f: &Fx, cx: &mut TestAppContext, text: &str) -> PathBuf {
    let path = f.dir.path().join("a.txt");
    fcard_io::fs::create_file(&path, text).expect("create");
    let p = path.clone();
    with_ws(f, cx, |ws, w, cx| ws.open_path(p, w, cx));
    settle(cx);
    path
}

fn fns(n: usize) -> String {
    let mut s = String::new();
    for i in 0..n {
        writeln!(s, "fn f{i}").ok();
    }
    s
}

fn version_of(f: &Fx, cx: &mut TestAppContext, path: &Path) -> (u64, Option<u64>) {
    cx.read(|cx| {
        let ws = f.ws.read(cx);
        (
            ws.document(path).expect("doc").version,
            ws.outline(path).map(|o| o.version),
        )
    })
}

/// Put the cursor at `line`, column 0, then send keys or text.
enum Input {
    Key(&'static str),
    Text(&'static str),
}

fn edit_at(f: &Fx, cx: &mut TestAppContext, path: &Path, line: u32, input: &Input) {
    let editor = cx.read(|cx| f.ws.read(cx).document(path).expect("doc").editor().clone());
    cx.update_window(f.window, |_, window, cx| {
        editor.update(cx, |s, cx| {
            s.set_cursor_position(Position::new(line, 0), window, cx);
            s.focus(window, cx);
        });
        window.render_frame(cx);
        match input {
            Input::Key(k) => window.press(k, cx),
            Input::Text(t) => window.input(t, cx),
        }
    })
    .expect("window");
    settle(cx);
}

fn hidden(f: &Fx, cx: &mut TestAppContext, path: &Path, n: usize) -> Vec<usize> {
    let editor = cx.read(|cx| f.ws.read(cx).document(path).expect("doc").editor().clone());
    editor.read_with(cx, |s, _| {
        (0..n)
            .filter(|l| s.display_map().is_buffer_line_hidden(*l))
            .collect()
    })
}

fn show(f: &Fx, cx: &mut TestAppContext, path: &Path, r: Option<RangeInclusive<u32>>) {
    let p = path.to_path_buf();
    with_ws(f, cx, |ws, w, cx| ws.set_visible_lines(&p, r, w, cx));
    cx.update_window(f.window, |_, window, cx| window.render_frame(cx))
        .expect("window");
    settle(cx);
}

#[gpui_kit::test]
fn outline_arrives_after_open_and_edit_and_drops_stale(cx: &mut TestAppContext) {
    let f = fixture(cx, Settings::default());
    let path = open(&f, cx, &fns(5));
    let (v, o) = version_of(&f, cx, &path);
    assert_eq!(o, Some(v), "outline after open");
    let ol = cx.read(|cx| f.ws.read(cx).outline(&path).map(|o| o.symbols.len()));
    assert_eq!(ol, Some(5));
    let before = f.calls.load(Ordering::SeqCst);
    edit_at(&f, cx, &path, 0, &Input::Text("fn new\n"));
    let ol = cx.read(|cx| f.ws.read(cx).outline(&path).map(|o| o.symbols.len()));
    assert_eq!(ol, Some(6), "outline after edit");
    assert_eq!(
        version_of(&f, cx, &path).1,
        Some(version_of(&f, cx, &path).0)
    );
    assert_eq!(f.calls.load(Ordering::SeqCst), before + 1, "one parse");
    // two edits inside the debounce window: the first parse never runs
    let before = f.calls.load(Ordering::SeqCst);
    let editor = cx.read(|cx| f.ws.read(cx).document(&path).expect("doc").editor().clone());
    cx.update_window(f.window, |_, window, cx| {
        editor.update(cx, |s, cx| s.focus(window, cx));
        window.input("a", cx);
        window.input("b", cx);
    })
    .expect("window");
    cx.run_until_parked();
    assert_eq!(f.calls.load(Ordering::SeqCst), before, "debounced");
    settle(cx);
    assert_eq!(f.calls.load(Ordering::SeqCst), before + 1);
    assert_eq!(
        version_of(&f, cx, &path).1,
        Some(version_of(&f, cx, &path).0)
    );
}

#[gpui_kit::test]
fn visible_lines_survive_edits(cx: &mut TestAppContext) {
    let f = fixture(cx, Settings::default());
    let path = open(&f, cx, &fns(30));
    show(&f, cx, &path, Some(10..=14));
    let shown = |h: &[usize], lo: usize, hi: usize| {
        h.first() == Some(&1) && !(lo..=hi).any(|l| h.contains(&l)) && h.contains(&(hi + 1))
    };
    let h = hidden(&f, cx, &path, 30);
    assert!(shown(&h, 10, 14) && !h.contains(&0), "initial {h:?}");
    // edit on the first line of the range: the editor drops that fold, the core re-applies it
    edit_at(&f, cx, &path, 12, &Input::Text("x"));
    let h = hidden(&f, cx, &path, 30);
    assert!(shown(&h, 10, 14), "after edit inside {h:?}");
    assert_eq!(f.ws_visible(cx, &path), Some(10..=14));
    // a line inserted at the top shifts the range
    edit_at(&f, cx, &path, 0, &Input::Key("enter"));
    assert_eq!(f.ws_visible(cx, &path), Some(11..=15));
    let h = hidden(&f, cx, &path, 31);
    assert!(shown(&h, 11, 15) && !h.contains(&0), "after import {h:?}");
    show(&f, cx, &path, None);
    assert_eq!(hidden(&f, cx, &path, 31), Vec::<usize>::new());
}

impl Fx {
    fn ws_visible(&self, cx: &mut TestAppContext, path: &Path) -> Option<RangeInclusive<u32>> {
        cx.read(|cx| self.ws.read(cx).visible_lines(path))
    }
}

#[gpui_kit::test]
fn open_symbol_and_cursor_emit_location_changed(cx: &mut TestAppContext) {
    let f = fixture(cx, Settings::default());
    let path = open(&f, cx, &fns(6));
    f.events.borrow_mut().clear();
    let p = path.clone();
    with_ws(&f, cx, |ws, w, cx| {
        ws.open_symbol(p, vec!["f3".into()], w, cx);
    });
    settle(cx);
    assert_eq!(
        f.events.borrow().first().map(String::as_str),
        Some("symbol f3")
    );
    f.events.borrow_mut().clear();
    edit_at(&f, cx, &path, 1, &Input::Key("right"));
    let ev = f.events.borrow().clone();
    assert!(ev.contains(&"symbol f1".to_owned()), "{ev:?}");
    f.events.borrow_mut().clear();
    edit_at(&f, cx, &path, 1, &Input::Key("right"));
    assert!(
        !f.events.borrow().iter().any(|e| e.starts_with("symbol")),
        "same symbol: no event"
    );
}

#[gpui_kit::test]
fn disabled_provider_means_no_outline(cx: &mut TestAppContext) {
    let settings = Settings {
        extras_disabled: vec!["lang".into()],
        ..Settings::default()
    };
    let f = fixture(cx, settings);
    let path = open(&f, cx, &fns(3));
    let (none, view) = cx.read(|cx| {
        let ws = f.ws.read(cx);
        (ws.outline(&path).is_none(), ws.type_view_at(&path, 0, cx))
    });
    assert!(none && view.is_none());
    assert_eq!(f.calls.load(Ordering::SeqCst), 0);
}

#[gpui_kit::test]
fn p6_set_visible_lines_on_5000_lines(cx: &mut TestAppContext) {
    let f = fixture(cx, Settings::default());
    let path = open(&f, cx, &fns(5000));
    let p = path.clone();
    let t = Instant::now();
    with_ws(&f, cx, |ws, w, cx| {
        ws.set_visible_lines(&p, Some(2500..=2520), w, cx);
    });
    cx.update_window(f.window, |_, window, cx| window.render_frame(cx))
        .expect("window");
    let took = t.elapsed();
    #[expect(clippy::print_stderr, reason = "report the P6 measurement")]
    {
        eprintln!("P6 set_visible_lines + frame, 5000 lines: {took:?}");
    }
    assert!(took < Duration::from_millis(100), "P6: {took:?}");
}
