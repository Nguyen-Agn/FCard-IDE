//! M1 flows on a headless window: documents, D2/D3 dialogs, extras (K1), hub (U3).
#![expect(
    clippy::expect_used,
    reason = "test fixture helpers; failing loudly is the point"
)]

use std::{cell::RefCell, path::PathBuf, rc::Rc, time::Instant};

use fcard_core::{
    Boot, Command, Extra, ExtraHost, Slot, VirtualDoc, Workspace, WorkspaceEvent, open_workspace,
};
use fcard_logic::{
    config::{Session, Settings},
    text::TextFormat,
};
use gpui_kit::{
    AnyWindowHandle, App, AppContext, Entity, IntoElement, ParentElement as _, Render,
    TestAppContext, Window, component::WindowExt as _, div, test::TestWindowExt,
};

type Log = Rc<RefCell<Vec<String>>>;

struct Probe {
    id: &'static str,
    log: Log,
    fail: bool,
}

struct Panel;
impl Render for Panel {
    fn render(&mut self, _: &mut Window, _: &mut gpui_kit::Context<Self>) -> impl IntoElement {
        div().child("probe panel")
    }
}

impl Extra for Probe {
    fn id(&self) -> &'static str {
        self.id
    }
    fn activate(&self, host: &mut ExtraHost, _: &mut App) -> anyhow::Result<()> {
        self.log.borrow_mut().push(format!("activate {}", self.id));
        if self.fail {
            anyhow::bail!("boom");
        }
        host.command(Command {
            id: "probe-run",
            action: Box::new(fcard_core::Back),
            title: "Probe",
            icon: "icons/play.svg",
            default_key: Some("f9"),
            hub: Some((2, 0)),
            enabled: |_| true,
        });
        host.view(Slot::Right, |_, cx| cx.new(|_| Panel).into());
        let log = self.log.clone();
        host.on_event(move |ev, _, _| {
            let name = match ev {
                WorkspaceEvent::DocumentOpened(_) => "opened",
                WorkspaceEvent::DocumentEdited { .. } => "edited",
                WorkspaceEvent::DocumentSaved(_) => "saved",
                _ => return,
            };
            log.borrow_mut().push(name.to_owned());
        });
        Ok(())
    }
}

struct Fixture {
    window: AnyWindowHandle,
    ws: Entity<Workspace>,
    dir: tempfile::TempDir,
}

fn boot(extras: Vec<Box<dyn Extra>>, settings: Settings, dir: &tempfile::TempDir) -> Boot {
    Boot {
        settings,
        session: Session::default(),
        notices: Vec::new(),
        extras,
        open: None,
        start: Instant::now(),
        config_dir: dir.path().join("config"),
        persist: false,
    }
}

fn fixture(cx: &mut TestAppContext, extras: Vec<Box<dyn Extra>>, settings: Settings) -> Fixture {
    let dir = tempfile::tempdir().expect("tempdir");
    let b = boot(extras, settings, &dir);
    cx.update(gpui_kit::init);
    let (window, ws) = cx.update(|cx| open_workspace(cx, b).expect("window"));
    Fixture { window, ws, dir }
}

fn with_ws<R>(
    f: &Fixture,
    cx: &mut TestAppContext,
    run: impl FnOnce(&mut Workspace, &mut Window, &mut gpui_kit::Context<Workspace>) -> R,
) -> R {
    cx.update_window(f.window, |_, window, cx| {
        f.ws.update(cx, |ws, cx| run(ws, window, cx))
    })
    .expect("window")
}

fn open(f: &Fixture, cx: &mut TestAppContext, name: &str, text: &str) -> PathBuf {
    let path = f.dir.path().join(name);
    fcard_io::fs::create_file(&path, text).expect("create");
    let p = path.clone();
    with_ws(f, cx, |ws, w, cx| ws.open_path(p, w, cx));
    cx.run_until_parked();
    path
}

/// Type into the active editor like a user: click it, then send text.
fn type_text(f: &Fixture, cx: &mut TestAppContext, path: &std::path::Path, text: &str) {
    let id = cx.read(|cx| {
        f.ws.read(cx)
            .document(path)
            .expect("doc")
            .editor()
            .entity_id()
    });
    cx.update_window(f.window, |_, window, cx| {
        window.render_frame(cx);
        window.click(("input", id), cx);
        window.input(text, cx);
    })
    .expect("window");
    cx.run_until_parked();
}

fn dirty(f: &Fixture, cx: &mut TestAppContext, path: &std::path::Path) -> Option<bool> {
    cx.read(|cx| {
        f.ws.read(cx)
            .document(path)
            .map(fcard_core::Document::is_dirty)
    })
}

#[gpui_kit::test]
fn open_edit_save_writes_file(cx: &mut TestAppContext) {
    let log = Log::default();
    let probe = Probe {
        id: "probe",
        log: log.clone(),
        fail: false,
    };
    let f = fixture(cx, vec![Box::new(probe)], Settings::default());
    let path = open(&f, cx, "a.txt", "hi\n");
    assert_eq!(dirty(&f, cx, &path), Some(false));
    type_text(&f, cx, &path, "X");
    assert_eq!(dirty(&f, cx, &path), Some(true));
    with_ws(&f, cx, Workspace::save_active);
    cx.run_until_parked();
    assert_eq!(dirty(&f, cx, &path), Some(false));
    let saved = fcard_io::fs::load(&path).expect("load").text;
    assert!(saved.contains('X') && saved.contains("hi"), "got {saved:?}");
    let events = log.borrow().clone();
    for want in ["opened", "edited", "saved"] {
        assert!(
            events.iter().any(|e| e == want),
            "missing {want} in {events:?}"
        );
    }
}

#[gpui_kit::test]
fn changed_on_disk_asks_instead_of_overwriting(cx: &mut TestAppContext) {
    let mut settings = Settings::default();
    settings.editor.autosave = false;
    let f = fixture(cx, Vec::new(), settings);
    let path = open(&f, cx, "b.txt", "one\n");
    type_text(&f, cx, &path, "Y");
    let theirs = "changed by another tool, longer\n";
    fcard_io::fs::save(
        &path,
        theirs,
        fcard_logic::text::TextFormat::default(),
        None,
    )
    .expect("save");
    with_ws(&f, cx, Workspace::save_active);
    cx.run_until_parked();
    let asked = cx
        .update_window(f.window, |_, w, cx| w.has_active_dialog(cx))
        .expect("window");
    assert!(asked, "D2: a dialog must ask before overwriting");
    assert_eq!(fcard_io::fs::load(&path).expect("load").text, theirs);
    assert_eq!(dirty(&f, cx, &path), Some(true));
}

#[gpui_kit::test]
fn closing_dirty_tab_asks_and_clean_tab_closes(cx: &mut TestAppContext) {
    let f = fixture(cx, Vec::new(), Settings::default());
    let clean = open(&f, cx, "c.txt", "x\n");
    with_ws(&f, cx, Workspace::close_active);
    cx.run_until_parked();
    assert_eq!(
        dirty(&f, cx, &clean),
        None,
        "clean tab closes without asking"
    );
    let path = open(&f, cx, "d.txt", "x\n");
    type_text(&f, cx, &path, "Z");
    with_ws(&f, cx, Workspace::close_active);
    cx.run_until_parked();
    let asked = cx
        .update_window(f.window, |_, w, cx| w.has_active_dialog(cx))
        .expect("window");
    assert!(asked, "D3: dirty close must ask Save / Discard / Cancel");
    assert_eq!(dirty(&f, cx, &path), Some(true), "tab stays until answered");
}

#[gpui_kit::test]
fn binary_file_gets_no_tab(cx: &mut TestAppContext) {
    let f = fixture(cx, Vec::new(), Settings::default());
    let path = f.dir.path().join("blob.bin");
    let p = path.clone();
    fcard_io::fs::create_file(&path, "a\0b").expect("create");
    with_ws(&f, cx, |ws, w, cx| ws.open_path(p, w, cx));
    cx.run_until_parked();
    assert_eq!(dirty(&f, cx, &path), None, "D7: no tab for binary files");
}

#[gpui_kit::test]
fn disabled_and_failing_extras_do_not_stop_the_app(cx: &mut TestAppContext) {
    let log = Log::default();
    let mk = |id, fail| -> Box<dyn Extra> {
        Box::new(Probe {
            id,
            log: log.clone(),
            fail,
        })
    };
    let mut settings = Settings::default();
    settings.extras_disabled.push("off".into());
    let f = fixture(
        cx,
        vec![mk("off", false), mk("bad", true), mk("good", false)],
        settings,
    );
    let seen = log.borrow().clone();
    assert!(
        !seen.iter().any(|e| e == "activate off"),
        "disabled extra must be skipped"
    );
    assert!(
        seen.iter().any(|e| e == "activate bad"),
        "failing extra was tried"
    );
    // The good extra's command reached the hub; the app is alive.
    let drawn = cx
        .update_window(f.window, |_, w, cx| {
            w.render_frame(cx);
            (
                w.try_find("hub-probe-run").is_some(),
                w.try_find("hub-save").is_some(),
            )
        })
        .expect("window");
    assert_eq!(
        drawn,
        (true, true),
        "hub is drawn from the registry (core + extra)"
    );
}

#[gpui_kit::test]
fn hub_button_runs_command(cx: &mut TestAppContext) {
    let f = fixture(cx, Vec::new(), Settings::default());
    let path = open(&f, cx, "e.txt", "k\n");
    type_text(&f, cx, &path, "Q");
    cx.update_window(f.window, |_, w, cx| {
        w.render_frame(cx);
        w.click("hub-save", cx);
    })
    .expect("window");
    cx.run_until_parked();
    assert_eq!(
        dirty(&f, cx, &path),
        Some(false),
        "Save button saved the file"
    );
}

#[gpui_kit::test]
fn back_and_forward_walk_the_history(cx: &mut TestAppContext) {
    let f = fixture(cx, Vec::new(), Settings::default());
    let a = open(&f, cx, "n1.txt", "1\n");
    let b = open(&f, cx, "n2.txt", "2\n");
    let active = |cx: &mut TestAppContext| {
        cx.read(|cx| f.ws.read(cx).active_document().map(|d| d.path.clone()))
    };
    assert_eq!(active(cx), Some(b.clone()));
    with_ws(&f, cx, Workspace::back);
    cx.run_until_parked();
    assert_eq!(active(cx), Some(a));
    with_ws(&f, cx, Workspace::forward);
    cx.run_until_parked();
    assert_eq!(active(cx), Some(b));
}

/// A single click in the tree previews a file without moving focus; `open_path` focuses the editor.
#[gpui_kit::test]
fn preview_keeps_focus_open_takes_it(cx: &mut TestAppContext) {
    use gpui_kit::Focusable as _;
    let f = fixture(cx, Vec::new(), Settings::default());
    let path = f.dir.path().join("a.txt");
    fcard_io::fs::create_file(&path, "x\n").expect("create");
    let editor_focused = |cx: &mut TestAppContext, p: &std::path::Path| {
        let p = p.to_path_buf();
        with_ws(&f, cx, move |ws, w, cx| {
            ws.document(&p)
                .expect("doc")
                .editor()
                .focus_handle(cx)
                .is_focused(w)
        })
    };
    let p = path.clone();
    with_ws(&f, cx, |ws, w, cx| ws.preview_path(p, w, cx));
    cx.run_until_parked();
    assert!(!editor_focused(cx, &path));
    let p = path.clone();
    with_ws(&f, cx, |ws, w, cx| ws.open_path(p, w, cx));
    cx.run_until_parked();
    assert!(editor_focused(cx, &path));
}

#[gpui_kit::test]
fn virtual_document_is_read_only_and_reused(cx: &mut TestAppContext) {
    let log = Log::default();
    let probe = Probe {
        id: "probe",
        log: log.clone(),
        fail: false,
    };
    let f = fixture(cx, vec![Box::new(probe)], Settings::default());
    let key = PathBuf::from("virtual://lib/String.class");
    let k = key.clone();
    with_ws(&f, cx, |ws, w, cx| {
        let doc = VirtualDoc {
            key: k,
            title: "Lib.txt".into(),
            text: "class String {}\n".into(),
            line: 0,
        };
        ws.open_virtual(doc, w, cx);
    });
    cx.run_until_parked();
    type_text(&f, cx, &key, "X");
    assert_eq!(dirty(&f, cx, &key), Some(false));
    let text =
        |cx: &mut TestAppContext| cx.read(|cx| f.ws.read(cx).document(&key).map(|d| d.text(cx)));
    assert_eq!(text(cx).as_deref(), Some("class String {}\n"));
    let k = key.clone();
    with_ws(&f, cx, |ws, w, cx| {
        let doc = VirtualDoc {
            key: k,
            title: "Lib.txt".into(),
            text: "other".into(),
            line: 1,
        };
        ws.open_virtual(doc, w, cx);
        ws.save_active(w, cx);
    });
    cx.run_until_parked();
    assert_eq!(text(cx).as_deref(), Some("class String {}\n"));
    assert!(!key.exists());
    assert!(
        !log.borrow().iter().any(|e| e != "activate probe"),
        "{:?}",
        log.borrow()
    );
    let name = cx.read(|cx| f.ws.read(cx).document(&key).map(fcard_core::Document::name));
    assert_eq!(name.as_deref(), Some("Lib.txt"));
}

fn undo_once(f: &Fixture, cx: &mut TestAppContext, path: &std::path::Path) -> String {
    cx.simulate_keystrokes(f.window, "ctrl-z");
    cx.run_until_parked();
    cx.read(|cx| f.ws.read(cx).document(path).map(|d| d.text(cx)))
        .expect("doc")
}

#[gpui_kit::test]
fn undo_takes_back_one_word_or_one_pause(cx: &mut TestAppContext) {
    let f = fixture(cx, Vec::new(), Settings::default());
    let path = open(&f, cx, "u.txt", "");
    type_text(&f, cx, &path, "");
    // Keystrokes without clicking (a click ends a step by itself).
    let keys = |cx: &mut TestAppContext, text: &str| {
        for c in text.chars() {
            cx.update_window(f.window, |_, window, cx| window.input(&c.to_string(), cx))
                .expect("window");
            cx.run_until_parked();
        }
    };
    keys(cx, "ab cd");
    assert_eq!(undo_once(&f, cx, &path), "ab ", "a word, not the whole run");

    keys(cx, "x");
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(2));
    cx.run_until_parked();
    keys(cx, "y");
    assert_eq!(undo_once(&f, cx, &path), "ab x", "a pause ends a step");
}

#[gpui_kit::test]
fn zoom_commands_scale_font_and_clamp(cx: &mut TestAppContext) {
    let f = fixture(cx, Vec::new(), Settings::default());
    let press = |cx: &mut TestAppContext, a: Box<dyn gpui_kit::Action>| {
        cx.update_window(f.window, |_, window, cx| window.dispatch_action(a, cx))
            .expect("window");
        cx.run_until_parked();
    };
    let zoom = |cx: &mut TestAppContext| cx.read(|cx| f.ws.read(cx).zoom());
    let size = |cx: &mut TestAppContext| cx.read(|cx| f.ws.read(cx).effective_font_size());
    let base = size(cx);
    press(cx, Box::new(fcard_core::ZoomIn));
    press(cx, Box::new(fcard_core::ZoomIn));
    press(cx, Box::new(fcard_core::ZoomOut));
    assert!((zoom(cx) - 1.1).abs() < 1e-4);
    assert!(size(cx) > base);
    for _ in 0..40 {
        press(cx, Box::new(fcard_core::ZoomIn));
    }
    assert!((zoom(cx) - 3.0).abs() < 1e-4);
    for _ in 0..60 {
        press(cx, Box::new(fcard_core::ZoomOut));
    }
    assert!((zoom(cx) - 0.5).abs() < 1e-4);
    press(cx, Box::new(fcard_core::ResetZoom));
    assert!((zoom(cx) - 1.0).abs() < 1e-4);
    assert!((size(cx) - base).abs() < 1e-4);
}

/// An extra with its own settings section.
struct Tuned;

#[derive(Default, serde::Serialize, serde::Deserialize)]
struct TunedSettings {
    depth: u32,
}

impl Extra for Tuned {
    fn id(&self) -> &'static str {
        "tuned"
    }
    fn activate(&self, host: &mut ExtraHost, _: &mut App) -> anyhow::Result<()> {
        let _: TunedSettings = host.settings();
        host.command(Command {
            id: "tuned-run",
            action: Box::new(fcard_core::Back),
            title: "Tuned",
            icon: "icons/play.svg",
            default_key: Some("f9"),
            hub: None,
            enabled: |_| true,
        });
        Ok(())
    }
}

#[gpui_kit::test]
fn settings_file_lists_every_default_and_keeps_user_edits(cx: &mut TestAppContext) {
    let f = fixture(cx, vec![Box::new(Tuned)], Settings::default());
    let path = cx.read(|cx| f.ws.read(cx).settings_path());
    let open = |cx: &mut TestAppContext| {
        with_ws(&f, cx, Workspace::open_settings_file);
        cx.run_until_parked();
        fcard_io::fs::load(&path).expect("settings").text
    };
    let text = open(cx);
    for want in ["[editor]", "[files]", "tuned-run = \"f9\"", "[tuned]"] {
        assert!(text.contains(want), "{want} missing in {text}");
    }
    // An empty file is filled in; anything else is the user's and stays.
    fcard_io::fs::save(&path, "\n", TextFormat::default(), None).expect("reset");
    assert!(open(cx).contains("[keymap]"));
    fcard_io::fs::save(&path, "[keymap]\n", TextFormat::default(), None).expect("edit");
    assert_eq!(open(cx), "[keymap]\n");
}

#[gpui_kit::test]
fn theme_button_cycles_and_saves(cx: &mut TestAppContext) {
    let f = fixture(cx, Vec::new(), Settings::default());
    let path = cx.read(|cx| f.ws.read(cx).settings_path());
    for want in [
        "light",
        "dark",
        "ayu-light",
        "ayu-mirage",
        "ayu-dark",
        "system",
    ] {
        with_ws(&f, cx, Workspace::cycle_theme);
        cx.run_until_parked();
        let text = fcard_io::fs::load(&path).expect("settings").text;
        let (s, _) = fcard_logic::config::parse_settings(&text).expect("valid");
        assert_eq!(s.editor.theme, want);
        let in_use = cx.read(|cx| {
            let t = gpui_kit::component::ActiveTheme::theme(cx);
            let c = if t.is_dark() {
                &t.dark_theme
            } else {
                &t.light_theme
            };
            c.name.to_string()
        });
        if want != "system" {
            let (name, _) = fcard_logic::config::theme_for(want, false);
            assert_eq!(in_use, name);
        }
    }
}

#[gpui_kit::test]
fn ui_changes_write_only_their_value(cx: &mut TestAppContext) {
    let f = fixture(cx, Vec::new(), Settings::default());
    let path = cx.read(|cx| f.ws.read(cx).settings_path());
    let write = |cx: &mut TestAppContext, key: &'static str, value: u32| {
        with_ws(&f, cx, move |ws, window, cx| {
            ws.change_setting(("editor", key), value.into(), window, cx);
        });
    };
    write(cx, "tab_size", 2);
    cx.run_until_parked();
    let text = fcard_io::fs::load(&path).expect("settings").text;
    let noted = format!("# mine\n{text}");
    fcard_io::fs::save(&path, &noted, TextFormat::default(), None).expect("note");
    // two quick clicks: neither write is lost
    write(cx, "tab_size", 8);
    write(cx, "font_size", 15);
    cx.run_until_parked();
    let text = fcard_io::fs::load(&path).expect("settings").text;
    assert!(text.starts_with("# mine\n"), "{text}");
    let (s, _) = fcard_logic::config::parse_settings(&text).expect("valid");
    assert_eq!((s.editor.tab_size, s.editor.font_size), (8, 15.0));
    // a broken file is never overwritten
    fcard_io::fs::save(&path, "[oops\n", TextFormat::default(), None).expect("break");
    write(cx, "tab_size", 3);
    cx.run_until_parked();
    assert_eq!(fcard_io::fs::load(&path).expect("settings").text, "[oops\n");
    with_ws(&f, cx, Workspace::show_settings);
    cx.run_until_parked();
    cx.update_window(f.window, |_, window, cx| window.render_frame(cx))
        .expect("window");
}

/// Many hub buttons, so the hub must wrap to several rows.
struct Many;

const MANY: [&str; 14] = [
    "m0", "m1", "m2", "m3", "m4", "m5", "m6", "m7", "m8", "m9", "m10", "m11", "m12", "m13",
];

impl Extra for Many {
    fn id(&self) -> &'static str {
        "many"
    }
    fn activate(&self, host: &mut ExtraHost, _: &mut App) -> anyhow::Result<()> {
        for (i, id) in MANY.iter().enumerate() {
            host.command(Command {
                id,
                action: Box::new(fcard_core::Back),
                title: "Many",
                icon: "icons/play.svg",
                default_key: None,
                hub: Some((5, i)),
                enabled: |_| true,
            });
        }
        Ok(())
    }
}

#[gpui_kit::test]
fn hub_shows_every_button_whole(cx: &mut TestAppContext) {
    let f = fixture(cx, vec![Box::new(Many)], Settings::default());
    let cells = cx
        .update_window(f.window, |_, w, cx| {
            w.render_frame(cx);
            let ids = ["hub-save"].into_iter().map(str::to_owned);
            let ids = ids.chain(MANY.iter().map(|m| format!("hub-{m}")));
            ids.map(|id| {
                let snap = w.find(gpui_kit::SharedString::from(id.clone()));
                (id, snap.bounds(), snap.visible())
            })
            .collect::<Vec<_>>()
        })
        .expect("window");
    // 21 buttons wrap to several rows of the right column, and the hub grows to show them all
    // (a fixed-height hub clipped the rows past the first).
    let mut rows: Vec<_> = cells.iter().map(|(_, b, _)| b.top()).collect();
    rows.sort();
    rows.dedup();
    assert!(rows.len() >= 2, "{rows:?}");
    for (id, b, visible) in cells {
        assert!(visible, "{id} {b:?} is clipped");
    }
}
