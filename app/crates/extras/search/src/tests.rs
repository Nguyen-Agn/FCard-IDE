//! Headless GPUI tests: the palette over a temp project (needs `rg` on PATH).

use std::time::{Duration, Instant};

use fcard_core::{Boot, Workspace, open_workspace};
use fcard_logic::config::{Session, Settings};
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, TestAppContext};

use crate::{
    Search,
    view::{Handle, Row, SearchView},
};

struct Fx {
    window: AnyWindowHandle,
    ws: Entity<Workspace>,
    _dir: tempfile::TempDir,
}

fn start(cx: &mut TestAppContext) -> Fx {
    let dir = tempfile::tempdir().expect("tempdir");
    fcard_io::fs::create_dir(&dir.path().join("src")).expect("mkdir");
    for (n, t) in [
        (
            "src/Account.java",
            "class Account {\n    long balance;\n}\n",
        ),
        ("src/Main.java", "class Main {}\n"),
    ] {
        fcard_io::fs::create_file(&dir.path().join(n), t).expect("write");
    }
    let boot = Boot {
        settings: Settings::default(),
        session: Session::default(),
        notices: Vec::new(),
        extras: vec![Box::new(Search)],
        open: Some(dir.path().to_path_buf()),
        start: Instant::now(),
        config_dir: dir.path().join(".cfg"),
        persist: false,
    };
    cx.update(gpui_kit::init);
    let (window, ws) = cx.update(|cx| open_workspace(cx, boot).expect("window"));
    cx.run_until_parked();
    Fx {
        window,
        ws,
        _dir: dir,
    }
}

fn palette(cx: &mut TestAppContext) -> Entity<SearchView> {
    cx.read(|cx| cx.global::<Handle>().0.clone())
}

/// Open the palette with `text` typed and wait for its results (rg runs on real threads).
fn type_query(f: &Fx, cx: &mut TestAppContext, text: &'static str) -> Vec<Row> {
    let p = palette(cx);
    cx.update_window(f.window, |_, w, cx| {
        p.update(cx, |v, cx| v.show(text, w, cx));
    })
    .expect("window");
    for _ in 0..50 {
        cx.executor().allow_parking();
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_millis(200));
        cx.run_until_parked();
        let rows = p.read_with(cx, |v, _| v.rows.clone());
        if !rows.is_empty() {
            return rows;
        }
    }
    Vec::new()
}

#[gpui_kit::test]
fn finds_file_and_opens_it(cx: &mut TestAppContext) {
    let f = start(cx);
    let rows = type_query(&f, cx, "acc");
    assert!(matches!(rows.first(), Some(Row::File(_, rel)) if rel.ends_with("Account.java")));
    let p = palette(cx);
    cx.update_window(f.window, |_, w, cx| {
        p.update(cx, |v, cx| v.accept(0, w, cx));
    })
    .expect("window");
    cx.run_until_parked();
    assert!(!p.read_with(cx, |v, _| v.open));
    let active = cx.read(|cx| f.ws.read(cx).active_document().map(|d| d.path.clone()));
    assert!(active.is_some_and(|p| p.ends_with("src/Account.java")));
}

#[gpui_kit::test]
fn lists_commands_after_gt(cx: &mut TestAppContext) {
    let f = start(cx);
    let rows = type_query(&f, cx, ">save");
    assert!(matches!(rows.first(), Some(Row::Command(_, "Save", Some(k))) if k == "ctrl-s"));
}

#[gpui_kit::test]
fn finds_text_after_slash(cx: &mut TestAppContext) {
    let f = start(cx);
    let rows = type_query(&f, cx, "/balance");
    let hit = rows.iter().find_map(|r| match r {
        Row::Text(h) => Some(h.clone()),
        _ => None,
    });
    let hit = hit.expect("a text hit");
    assert!(hit.path.ends_with("src/Account.java"));
    assert_eq!((hit.line, hit.col), (1, 9));
}

#[test]
fn symbol_fallback_searches_open_outlines() {
    let text = "class Account {\n    long balance;\n    void deposit(long a) {}\n}\n";
    let outline = fcard_logic::outline::java::outline(text, 1);
    let path = std::path::Path::new("/p/Account.java");
    let hits = crate::view::outline_hits("depo", std::iter::once((path, &outline)));
    let hit = hits.first().expect("a hit");
    assert_eq!(
        (hit.name.as_str(), hit.container.as_str()),
        ("deposit", "Account")
    );
    assert_eq!(hit.location.line, 2);
    let none = crate::view::outline_hits("zzz", std::iter::once((path, &outline)));
    assert_eq!(none.len(), 0);
}

#[gpui_kit::test]
fn escape_closes_the_palette(cx: &mut TestAppContext) {
    let f = start(cx);
    let p = palette(cx);
    cx.update_window(f.window, |_, w, cx| p.update(cx, |v, cx| v.show("", w, cx)))
        .expect("window");
    cx.run_until_parked();
    cx.simulate_keystrokes(f.window, "escape");
    cx.run_until_parked();
    assert!(!p.read_with(cx, |v, _| v.open));
}

#[gpui_kit::test]
fn clicking_elsewhere_closes_the_palette(cx: &mut TestAppContext) {
    let f = start(cx);
    let p = palette(cx);
    cx.update_window(f.window, |_, w, cx| {
        w.activate_window();
        p.update(cx, |v, cx| v.show("", w, cx));
    })
    .expect("window");
    cx.run_until_parked();
    assert!(p.read_with(cx, |v, _| v.open));
    let other = cx.update(|cx| cx.focus_handle());
    cx.update_window(f.window, |_, w, cx| other.focus(w, cx))
        .expect("window");
    cx.run_until_parked();
    assert!(!p.read_with(cx, |v, _| v.open));
}
