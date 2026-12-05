//! Headless GPUI tests with a Java-structure fake (the java extra may not be a dependency).

use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use fcard_core::{
    Boot, Extra, ExtraHost, StructureProvider, Workspace, WorkspaceEvent, open_workspace,
};
use fcard_logic::{
    config::{Session, Settings},
    outline::{
        Outline, TypeView,
        java::{outline, referenced_types},
        type_view,
    },
};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Entity, TestAppContext, component::input::Position,
};

use crate::{
    Panel,
    view::{Handle, PanelView, open_member},
};

struct Fake;
impl StructureProvider for Fake {
    fn handles(&self, p: &Path) -> bool {
        p.extension().is_some_and(|e| e == "java")
    }
    fn outline(&self, text: &str, version: u64) -> Outline {
        outline(text, version)
    }
    fn type_view(&self, text: &str, o: &Outline, path: &[String]) -> Option<TypeView> {
        type_view(o, path, referenced_types(text, o, path))
    }
}

type Symbols = Rc<RefCell<Vec<Vec<String>>>>;

struct Lang(Symbols);
impl Extra for Lang {
    fn id(&self) -> &'static str {
        "lang"
    }
    fn activate(&self, host: &mut ExtraHost, _: &mut App) -> anyhow::Result<()> {
        host.structure_provider(Arc::new(Fake));
        let seen = self.0.clone();
        host.on_event(move |ev, _, _| {
            if let WorkspaceEvent::LocationChanged(l) = ev {
                seen.borrow_mut().extend(l.symbol.clone());
            }
        });
        Ok(())
    }
}

struct Fx {
    window: AnyWindowHandle,
    ws: Entity<Workspace>,
    dir: tempfile::TempDir,
    seen: Symbols,
}

const ACCOUNT: &str = include_str!("../../../../testdata/Account.java");

fn start(cx: &mut TestAppContext, settings: Settings, files: &[(&str, &str)]) -> Fx {
    let dir = tempfile::tempdir().expect("tempdir");
    for (n, t) in files {
        fcard_io::fs::create_file(&dir.path().join(n), t).expect("create");
    }
    let seen = Symbols::default();
    let boot = Boot {
        settings,
        session: Session::default(),
        notices: Vec::new(),
        extras: vec![Box::new(Lang(seen.clone())), Box::new(Panel)],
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
        dir,
        seen,
    }
}

fn settle(cx: &mut TestAppContext) {
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(400));
    cx.run_until_parked();
}

fn open(f: &Fx, cx: &mut TestAppContext, name: &str) -> PathBuf {
    let path = f.dir.path().join(name);
    let p = path.clone();
    cx.update_window(f.window, |_, w, cx| {
        f.ws.update(cx, |ws, cx| ws.open_path(p, w, cx));
    })
    .expect("window");
    settle(cx);
    path
}

fn cursor_line(f: &Fx, cx: &mut TestAppContext, path: &Path, line: u32) {
    let editor = cx.read(|cx| f.ws.read(cx).document(path).expect("doc").editor().clone());
    cx.update_window(f.window, |_, window, cx| {
        editor.update(cx, |s, cx| {
            s.set_cursor_position(Position::new(line, 0), window, cx);
            s.focus(window, cx);
        });
        window.render_frame(cx);
        window.press("right", cx);
    })
    .expect("window");
    settle(cx);
}

fn panel(cx: &mut TestAppContext) -> Entity<PanelView> {
    cx.read(|cx| cx.global::<Handle>().0.clone())
}

fn names(m: &[fcard_logic::outline::Member]) -> Vec<&str> {
    m.iter().map(|m| m.name.as_str()).collect()
}

#[gpui_kit::test]
fn lists_members_in_source_order_with_focus_used_and_links(cx: &mut TestAppContext) {
    let f = start(
        cx,
        Settings::default(),
        &[
            ("Account.java", ACCOUNT),
            ("String.java", "class String {}"),
        ],
    );
    let path = open(&f, cx, "Account.java");
    cursor_line(&f, cx, &path, 10); // inside deposit
    let p = panel(cx);
    p.read_with(cx, |v, _| {
        let tv = v.view.as_ref().expect("view");
        assert_eq!(tv.name, "Account");
        assert_eq!(names(&tv.fields), ["id", "balance"]);
        assert_eq!(
            names(&tv.methods),
            ["Account", "deposit", "withdraw", "getBalance", "getId"]
        );
        let key = |n: &str| {
            tv.fields
                .iter()
                .chain(&tv.methods)
                .find(|m| m.name == n)
                .map(|m| m.path.clone())
        };
        assert_eq!(v.focused, key("deposit"));
        assert!(v.used.contains(&key("balance").expect("balance")));
        assert!(!v.used.contains(&key("id").expect("id")));
        assert!(
            v.links
                .iter()
                .any(|(n, f)| n == "String" && f.ends_with("String.java"))
        );
    });
}

#[gpui_kit::test]
fn click_opens_symbol_and_static_is_flagged(cx: &mut TestAppContext) {
    let src = "class A {\n    static int count;\n    int x;\n}\n";
    let f = start(cx, Settings::default(), &[("A.java", src)]);
    let path = open(&f, cx, "A.java");
    cursor_line(&f, cx, &path, 2);
    let p = panel(cx);
    let (sym, statics) = p.read_with(cx, |v, _| {
        let tv = v.view.clone().expect("view");
        (
            tv.fields.first().map(|m| m.path.clone()),
            tv.fields.iter().map(|m| m.is_static).collect::<Vec<_>>(),
        )
    });
    assert_eq!(statics, [true, false]);
    f.seen.borrow_mut().clear();
    let (ws, sym) = (f.ws.clone(), sym.expect("count"));
    cx.update_window(f.window, |_, w, cx| {
        open_member(&ws, Some(path), sym.clone(), w, cx);
    })
    .expect("window");
    settle(cx);
    assert!(f.seen.borrow().contains(&sym));
}

#[gpui_kit::test]
fn disabled_panel_k1(cx: &mut TestAppContext) {
    let s = Settings {
        extras_disabled: vec!["panel".into()],
        ..Settings::default()
    };
    let f = start(cx, s, &[("Account.java", ACCOUNT)]);
    open(&f, cx, "Account.java");
    assert!(cx.read(|cx| cx.try_global::<Handle>().is_none()));
}

/// Opening a file (no symbol under the cursor yet) still shows its first type.
#[gpui_kit::test]
fn shows_first_type_without_symbol(cx: &mut TestAppContext) {
    let f = start(cx, Settings::default(), &[("Account.java", ACCOUNT)]);
    open(&f, cx, "Account.java");
    panel(cx).read_with(cx, |v, _| {
        assert_eq!(v.view.as_ref().map(|t| t.name.as_str()), Some("Account"));
    });
}

#[test]
fn member_parts_split_name_params_and_type() {
    use fcard_logic::outline::{Member, SymbolKind};
    let m = |kind, detail: &str| Member {
        name: "f".into(),
        key: "f".into(),
        kind,
        detail: detail.into(),
        is_static: false,
        path: vec!["f".into()],
        lines: 0..=0,
    };
    let s = |t: (&str, &str, &str)| (t.0.to_owned(), t.1.to_owned(), t.2.to_owned());
    let parts = crate::view::parts;
    assert_eq!(
        parts(&m(SymbolKind::Method, "(long a) : void")),
        s(("f", "(long a)", "void"))
    );
    assert_eq!(
        parts(&m(SymbolKind::Constructor, "(String id)")),
        s(("f", "(String id)", ""))
    );
    assert_eq!(
        parts(&m(SymbolKind::Field, "String")),
        s(("f", "", "String"))
    );
}

#[gpui_kit::test]
fn clicked_method_stays_highlighted(cx: &mut TestAppContext) {
    let f = start(cx, Settings::default(), &[("Account.java", ACCOUNT)]);
    let path = open(&f, cx, "Account.java");
    let p = panel(cx);
    let deposit = p.read_with(cx, |v, _| {
        let tv = v.view.as_ref().expect("view");
        tv.methods
            .iter()
            .find(|m| m.name == "deposit")
            .map(|m| m.path.clone())
    });
    let deposit = deposit.expect("deposit");
    let ws = f.ws.clone();
    let sym = deposit.clone();
    cx.update_window(f.window, |_, w, cx| {
        open_member(&ws, Some(path), sym, w, cx);
    })
    .expect("window");
    settle(cx);
    p.read_with(cx, |v, _| assert_eq!(v.focused, Some(deposit)));
}

#[gpui_kit::test]
fn nested_types_link_both_ways_and_new_method_is_added(cx: &mut TestAppContext) {
    let src =
        "public class A {\n    static B b;\n\n    static class B {\n        int x;\n    }\n}\n";
    let f = start(cx, Settings::default(), &[("A.java", src)]);
    let path = open(&f, cx, "A.java");
    let p = panel(cx);
    let local = |cx: &mut TestAppContext| cx.read(|cx| p.read(cx).local.clone());
    assert_eq!(
        local(cx),
        [("B".to_owned(), vec!["A".to_owned(), "B".to_owned()])]
    );
    cursor_line(&f, cx, &path, 4);
    assert_eq!(local(cx), [("A".to_owned(), vec!["A".to_owned()])]);

    cx.update_window(f.window, |_, window, cx| {
        p.update(cx, |v, cx| v.new_method(window, cx));
    })
    .expect("window");
    settle(cx);
    cx.update_window(f.window, |_, window, cx| window.input("go", cx))
        .expect("window");
    settle(cx);
    let text = cx.read(|cx| f.ws.read(cx).text(&path, cx).expect("text"));
    assert!(
        text.contains("        int x;\n\n        void go() {\n        }\n    }\n}\n"),
        "{text}"
    );
}
