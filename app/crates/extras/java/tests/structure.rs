//! The java extra feeds the core's outline service and type view for `*.java` files.

use std::time::Instant;

use fcard_core::{Boot, Workspace, open_workspace};
use fcard_extra_java::Java;
use fcard_logic::config::{Session, Settings};
use gpui_kit::{AppContext, TestAppContext};

const SRC: &str = "class Account {\n    long balance;\n    void deposit(long amount) {\n        balance += amount;\n    }\n}\n";

#[gpui_kit::test]
fn outline_and_type_view_for_java(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("tempdir");
    let boot = Boot {
        settings: Settings::default(),
        session: Session::default(),
        notices: Vec::new(),
        extras: vec![Box::new(Java)],
        open: None,
        start: Instant::now(),
        config_dir: dir.path().join("config"),
        persist: false,
    };
    cx.update(gpui_kit::init);
    let (window, ws) = cx.update(|cx| open_workspace(cx, boot).expect("window"));
    let path = dir.path().join("Account.java");
    fcard_io::fs::create_file(&path, SRC).expect("create");
    let p = path.clone();
    cx.update_window(window, |_, w, cx| {
        ws.update(cx, |ws, cx| ws.open_path(p, w, cx));
    })
    .expect("window");
    cx.run_until_parked();
    let (outline_len, view) = cx.read(|cx| {
        let ws: &Workspace = ws.read(cx);
        let top = ws.outline(&path).map(|o| o.symbols.len());
        (
            top,
            ws.type_view_at(&path, SRC.find("balance").unwrap_or(0), cx),
        )
    });
    assert_eq!(outline_len, Some(1));
    let view = view.expect("type view");
    assert_eq!(view.name, "Account");
    assert_eq!(view.fields.len(), 1);
    assert_eq!(view.methods.len(), 1);
}
