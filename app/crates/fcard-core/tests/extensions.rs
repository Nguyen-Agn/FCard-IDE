//! The Extensions tab opens in the center, draws one row per language, and closes like a tab.

use std::time::Instant;

use fcard_core::{Boot, Extra, ExtraHost, Package, open_workspace};
use fcard_logic::config::{Session, Settings};
use gpui_kit::{App, AppContext as _, TestAppContext, test::TestWindowExt as _};

struct Lang;
impl Extra for Lang {
    fn id(&self) -> &'static str {
        "lang"
    }
    fn activate(&self, _: &mut ExtraHost, _: &mut App) -> anyhow::Result<()> {
        Ok(())
    }
    fn package(&self) -> Option<Package> {
        Some(Package {
            title: "Lang",
            server: "lang-server",
            install: None,
        })
    }
}

#[gpui_kit::test]
fn opens_renders_and_closes_as_a_tab(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("tmp");
    let boot = Boot {
        settings: Settings::default(),
        session: Session::default(),
        notices: Vec::new(),
        extras: vec![Box::new(Lang)],
        open: None,
        start: Instant::now(),
        config_dir: dir.path().join("config"),
        persist: false,
    };
    cx.update(gpui_kit::init);
    let (window, ws) = cx.update(|cx| open_workspace(cx, boot).expect("window"));
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        ws.update(cx, |ws, cx| ws.show_extensions(window, cx));
        window.render_frame(cx);
    })
    .expect("window");
    assert!(cx.read(|cx| ws.read(cx).extensions_shown()));
    cx.update_window(window, |_, window, cx| {
        ws.update(cx, |ws, cx| ws.close_active(window, cx));
        window.render_frame(cx);
    })
    .expect("window");
    assert!(!cx.read(|cx| ws.read(cx).extensions_shown()));
}
