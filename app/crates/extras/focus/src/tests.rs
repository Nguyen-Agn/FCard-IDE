//! Headless GPUI tests: focus a member, keep it through edits, follow the caret, toggle, K1, session.

use std::{
    fmt::Write as _,
    ops::RangeInclusive,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use fcard_core::{Boot, Extra, ExtraHost, StructureProvider, Workspace, open_workspace};
use fcard_logic::{
    config::{Session, Settings},
    outline::{Outline, TypeView, java},
};
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Entity, TestAppContext, Window,
    component::input::Position, test::TestWindowExt as _,
};

use crate::{Focus, state::Shared};

const SRC: &str = "public class Account {
    private final String id;
    private long balance;

    public Account(String id) {
        this.id = id;
    }

    public void deposit(long amount) {
        if (amount <= 0) throw new IllegalArgumentException(\"amount\");
        balance += amount;
    }

    public boolean withdraw(long amount) {
        if (amount <= 0 || amount > balance) return false;
        balance -= amount;
        return true;
    }

    public long getBalance() {
        return balance;
    }
}
";

const DEPOSIT: [&str; 2] = ["Account", "deposit(long)"];

struct JavaOutline;
impl StructureProvider for JavaOutline {
    fn handles(&self, path: &Path) -> bool {
        path.extension().is_some_and(|e| e == "java")
    }
    fn outline(&self, text: &str, version: u64) -> Outline {
        java::outline(text, version)
    }
    fn type_view(&self, _: &str, _: &Outline, _: &[String]) -> Option<TypeView> {
        None
    }
}

struct Lang;
impl Extra for Lang {
    fn id(&self) -> &'static str {
        "lang"
    }
    fn activate(&self, host: &mut ExtraHost, _: &mut App) -> anyhow::Result<()> {
        host.structure_provider(Arc::new(JavaOutline));
        Ok(())
    }
}

struct Fx {
    window: AnyWindowHandle,
    ws: Entity<Workspace>,
    path: PathBuf,
    _dir: tempfile::TempDir,
}

fn settle(cx: &mut TestAppContext) {
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(400));
    cx.run_until_parked();
}

fn start(cx: &mut TestAppContext, src: &str, disabled: bool, remember: Option<&[&str]>) -> Fx {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("Account.java");
    fcard_io::fs::create_file(&path, src).expect("create");
    let mut session = Session::default();
    if let Some(keys) = remember {
        let value = serde_json::json!({ path.to_string_lossy(): keys });
        session.extras.insert("focus".into(), value);
    }
    let settings = Settings {
        extras_disabled: if disabled {
            vec!["focus".into()]
        } else {
            vec![]
        },
        ..Settings::default()
    };
    let boot = Boot {
        settings,
        session,
        notices: Vec::new(),
        extras: vec![Box::new(Lang), Box::new(Focus)],
        open: None,
        start: Instant::now(),
        config_dir: dir.path().join("config"),
        persist: false,
    };
    cx.update(gpui_kit::init);
    let (window, ws) = cx.update(|cx| open_workspace(cx, boot).expect("window"));
    let f = Fx {
        window,
        ws,
        path: path.clone(),
        _dir: dir,
    };
    f.ws_do(cx, |ws, w, cx| ws.open_path(path, w, cx));
    settle(cx);
    f
}

impl Fx {
    fn ws_do(
        &self,
        cx: &mut TestAppContext,
        run: impl FnOnce(&mut Workspace, &mut Window, &mut gpui_kit::Context<Workspace>),
    ) {
        cx.update_window(self.window, |_, window, cx| {
            self.ws.update(cx, |ws, cx| run(ws, window, cx));
        })
        .expect("window");
    }

    fn editor(&self, cx: &mut TestAppContext) -> Entity<gpui_kit::component::input::EditorState> {
        cx.read(|cx| {
            self.ws
                .read(cx)
                .document(&self.path)
                .expect("doc")
                .editor()
                .clone()
        })
    }

    fn open_symbol(&self, cx: &mut TestAppContext, sym: &[&str]) {
        let (p, s) = (
            self.path.clone(),
            sym.iter().map(|k| (*k).to_owned()).collect(),
        );
        self.ws_do(cx, |ws, w, cx| ws.open_symbol(p, s, w, cx));
        self.frame(cx);
        settle(cx);
    }

    fn frame(&self, cx: &mut TestAppContext) {
        cx.update_window(self.window, |_, window, cx| window.render_frame(cx))
            .expect("window");
    }

    /// Run `f` on the focused editor, then let outline and folds settle.
    fn edit(
        &self,
        cx: &mut TestAppContext,
        f: impl FnOnce(
            &mut gpui_kit::component::input::EditorState,
            &mut Window,
            &mut gpui_kit::Context<gpui_kit::component::input::EditorState>,
        ),
    ) {
        let editor = self.editor(cx);
        cx.update_window(self.window, |_, window, cx| {
            editor.update(cx, |s, cx| {
                s.focus(window, cx);
                f(s, window, cx);
            });
            window.render_frame(cx);
        })
        .expect("window");
        settle(cx);
    }

    fn goto(&self, cx: &mut TestAppContext, line: u32, col: u32) {
        self.edit(cx, |s, w, cx| {
            s.set_cursor_position(Position::new(line, col), w, cx);
        });
    }

    fn press(&self, cx: &mut TestAppContext, key: &'static str) {
        self.edit(cx, |_, _, _| {});
        cx.update_window(self.window, |_, window, cx| window.press(key, cx))
            .expect("window");
        settle(cx);
    }

    fn visible(&self, cx: &mut TestAppContext) -> Option<RangeInclusive<u32>> {
        cx.read(|cx| self.ws.read(cx).visible_lines(&self.path))
    }

    fn name(&self, cx: &mut TestAppContext) -> Option<String> {
        cx.read(|cx| cx.global::<Shared>().0.borrow().name_of(&self.path))
    }

    fn hidden(&self, cx: &mut TestAppContext, n: usize) -> Vec<usize> {
        self.editor(cx).read_with(cx, |s, _| {
            (0..n)
                .filter(|l| s.display_map().is_buffer_line_hidden(*l))
                .collect()
        })
    }
}

#[gpui_kit::test]
fn focus_method_shows_line_zero_and_its_span(cx: &mut TestAppContext) {
    let f = start(cx, SRC, false, None);
    f.open_symbol(cx, &DEPOSIT);
    assert_eq!(f.visible(cx), Some(8..=11));
    assert_eq!(f.name(cx).as_deref(), Some("deposit"));
    let want: Vec<usize> = (1..8).chain(12..22).collect();
    assert_eq!(f.hidden(cx, 22), want);
}

#[gpui_kit::test]
fn banner_counts_errors_in_hidden_lines(cx: &mut TestAppContext) {
    use gpui_kit::base::input::{Diagnostic, DiagnosticSeverity};
    let f = start(cx, SRC, false, None);
    f.open_symbol(cx, &DEPOSIT);
    let banner = |cx: &mut TestAppContext| {
        cx.read(|cx| f.ws.read(cx).banner(&f.path).map(|b| b.tooltip.to_string()))
    };
    assert!(banner(cx).is_some_and(|t| !t.contains("errors")));
    // One error inside the method (line 9), one hidden (line 13): diagnostics arrive after the focus.
    f.edit(cx, |s, _, cx| {
        let text = s.text().clone();
        if let Some(set) = s.diagnostics_mut() {
            set.reset(&text);
            for line in [9, 13] {
                let at = Position::new(line, 8);
                set.push(Diagnostic::new(at..at, "boom").with_severity(DiagnosticSeverity::Error));
            }
        }
        cx.notify();
    });
    assert!(
        banner(cx).is_some_and(|t| t.contains("1 hidden errors")),
        "{:?}",
        banner(cx)
    );
}

#[gpui_kit::test]
fn field_and_type_symbols_focus_too(cx: &mut TestAppContext) {
    let f = start(cx, SRC, false, None);
    f.open_symbol(cx, &["Account", "balance"]);
    assert_eq!(f.visible(cx), Some(2..=2));
    f.open_symbol(cx, &["Account"]);
    assert_eq!(f.visible(cx), Some(0..=22));
}

#[gpui_kit::test]
fn typing_inside_keeps_focus(cx: &mut TestAppContext) {
    let f = start(cx, SRC, false, None);
    f.open_symbol(cx, &DEPOSIT);
    f.goto(cx, 10, 0);
    f.edit(cx, |s, w, cx| s.insert("// x\n", w, cx));
    assert_eq!(f.visible(cx), Some(8..=12));
    assert_eq!(f.name(cx).as_deref(), Some("deposit"));
}

#[gpui_kit::test]
fn import_at_top_keeps_the_same_method(cx: &mut TestAppContext) {
    let f = start(cx, SRC, false, None);
    f.open_symbol(cx, &DEPOSIT);
    f.goto(cx, 9, 0);
    // like an auto-import: text goes in at the top, the caret stays in the method
    f.edit(cx, |s, w, cx| {
        s.set_selected_range(0..0, cx);
        s.insert("import java.util.List;\n", w, cx);
        s.set_cursor_position(Position::new(10, 0), w, cx);
    });
    assert_eq!(f.visible(cx), Some(9..=12));
    assert_eq!(f.name(cx).as_deref(), Some("deposit"));
}

#[gpui_kit::test]
fn rename_keeps_focus_after_outline_changed(cx: &mut TestAppContext) {
    let f = start(cx, SRC, false, None);
    f.open_symbol(cx, &DEPOSIT);
    let at = SRC.find("deposit").expect("deposit");
    f.edit(cx, |s, _, cx| {
        s.set_selected_range(at..at + "deposit".len(), cx);
    });
    cx.update_window(f.window, |_, window, cx| window.input("put", cx))
        .expect("window");
    settle(cx);
    assert_eq!(f.visible(cx), Some(8..=11));
    assert_eq!(f.name(cx).as_deref(), Some("put"));
}

#[gpui_kit::test]
fn caret_jump_to_another_method_retargets_but_not_after_the_brace(cx: &mut TestAppContext) {
    let f = start(cx, SRC, false, None);
    f.open_symbol(cx, &DEPOSIT);
    // just after the closing `}` of deposit: same line as its last line, stay
    f.goto(cx, 11, 5);
    assert_eq!(f.visible(cx), Some(8..=11));
    assert_eq!(f.name(cx).as_deref(), Some("deposit"));
    f.goto(cx, 14, 0);
    assert_eq!(f.visible(cx), Some(13..=17));
    assert_eq!(f.name(cx).as_deref(), Some("withdraw"));
    // one line past the end (Enter, arrow down): grow and keep the focus
    f.goto(cx, 18, 0);
    assert_eq!(f.visible(cx), Some(13..=18));
    assert_eq!(f.name(cx).as_deref(), Some("withdraw"));
    // the class body further away: show the whole file
    f.goto(cx, 3, 0);
    assert_eq!(f.visible(cx), None);
}

#[gpui_kit::test]
fn half_typed_brace_never_moves_focus_to_another_class(cx: &mut TestAppContext) {
    let src = "class A {
    static void get() {
        int a = 0;
    }
}
class B {
    void longer() {
        int b = 0;
        b++;
        b++;
        b++;
    }
}
";
    let f = start(cx, src, false, None);
    f.open_symbol(cx, &["A", "get()"]);
    // A stray `{` in the signature stretches `get` over the rest of the file.
    let at = src.find("void get").expect("get");
    f.edit(cx, |s, w, cx| {
        s.set_selected_range(at..at, cx);
        s.insert("{", w, cx);
    });
    f.edit(cx, |s, w, cx| {
        s.set_selected_range(at..at + 1, cx);
        s.insert("", w, cx);
    });
    assert_eq!(f.name(cx).as_deref(), Some("get"));
    assert_eq!(f.visible(cx), Some(1..=3));
}

#[gpui_kit::test]
fn unfolding_by_hand_during_focus_is_undone(cx: &mut TestAppContext) {
    let f = start(cx, SRC, false, None);
    f.open_symbol(cx, &DEPOSIT);
    let hidden = f.hidden(cx, 22);
    // What a click on the `>` of line 0 does.
    f.edit(cx, |s, w, cx| {
        s.set_folding(false, w, cx);
        s.set_folding(true, w, cx);
        cx.notify();
    });
    assert_eq!(f.hidden(cx, 22), hidden);
}

#[gpui_kit::test]
fn a_method_added_while_focused_takes_the_focus(cx: &mut TestAppContext) {
    let f = start(cx, SRC, false, None);
    f.open_symbol(cx, &DEPOSIT);
    let at = SRC.rfind('}').expect("brace");
    // The panel's "New Method": insert, open the symbol while the outline is stale, select.
    let editor = f.editor(cx);
    let path = f.path.clone();
    f.ws_do(cx, |_, w, cx| {
        editor.update(cx, |s, cx| {
            s.set_selected_range(at..at, cx);
            s.insert("\n    void added() {\n    }\n", w, cx);
            let name = at + "\n    void ".len();
            s.set_selected_range(name..name + "added".len(), cx);
        });
        let sym = vec!["Account".to_owned(), "added()".to_owned()];
        cx.defer_in(w, move |ws, w, cx| ws.open_symbol(path, sym, w, cx));
    });
    f.frame(cx);
    settle(cx);
    assert_eq!(f.name(cx).as_deref(), Some("added"));
    assert_eq!(f.visible(cx), Some(23..=24));
    assert!(f.hidden(cx, 26).contains(&9));
}

#[gpui_kit::test]
fn toggle_and_exit_with_keys(cx: &mut TestAppContext) {
    let f = start(cx, SRC, false, None);
    f.goto(cx, 9, 0);
    f.press(cx, "alt-f");
    assert_eq!(f.visible(cx), Some(8..=11));
    f.press(cx, "alt-f");
    assert_eq!(f.visible(cx), None);
    assert_eq!(f.hidden(cx, 22), Vec::<usize>::new());
    f.press(cx, "alt-f");
    assert_eq!(f.visible(cx), Some(8..=11));
    f.press(cx, "escape");
    assert_eq!(f.visible(cx), None);
    assert_eq!(f.name(cx), None);
}

#[gpui_kit::test]
fn disabled_extra_does_nothing(cx: &mut TestAppContext) {
    let f = start(cx, SRC, true, None);
    f.open_symbol(cx, &DEPOSIT);
    assert_eq!(f.visible(cx), None);
    assert!(cx.read(|cx| f.ws.read(cx).outline(&f.path).is_some()));
}

#[gpui_kit::test]
fn session_restores_the_focused_symbol(cx: &mut TestAppContext) {
    let f = start(cx, SRC, false, Some(&DEPOSIT));
    assert_eq!(f.visible(cx), Some(8..=11));
}

#[gpui_kit::test]
fn p6_focus_switch_on_5000_lines(cx: &mut TestAppContext) {
    let mut src = String::from("public class Big {\n");
    for i in 0..1000 {
        writeln!(
            src,
            "    void m{i}() {{\n        int a = {i};\n        a++;\n        a--;\n    }}"
        )
        .ok();
    }
    src.push_str("}\n");
    let f = start(cx, &src, false, None);
    f.open_symbol(cx, &["Big", "m500()"]);
    assert!(f.visible(cx).is_some());
    let t = Instant::now();
    let (p, s) = (f.path.clone(), vec!["Big".to_owned(), "m700()".to_owned()]);
    f.ws_do(cx, |ws, w, cx| ws.open_symbol(p, s, w, cx));
    cx.run_until_parked();
    f.frame(cx);
    let took = t.elapsed();
    #[expect(clippy::print_stderr, reason = "report the P6 measurement")]
    {
        eprintln!("P6 focus switch, 5000 lines: {took:?}");
    }
    assert_eq!(f.visible(cx), Some(3501..=3505));
    assert!(took < Duration::from_millis(100), "P6: {took:?}");
}

#[gpui_kit::test]
fn file_wide_keys_stay_inside_the_focus(cx: &mut TestAppContext) {
    let f = start(cx, SRC, false, None);
    f.open_symbol(cx, &DEPOSIT);
    for key in ["ctrl-end", "ctrl-home", "pagedown", "pageup", "ctrl-a"] {
        f.press(cx, key);
        assert_eq!(f.visible(cx), Some(8..=11), "{key}");
    }
    let selected = f.editor(cx).read_with(cx, |s, _| s.selected_value());
    assert!(
        selected.starts_with("    public void deposit"),
        "{selected}"
    );
    assert!(selected.ends_with('}'), "{selected}");
}

#[gpui_kit::test]
fn copy_line_keys_duplicate_inside_the_focus(cx: &mut TestAppContext) {
    let f = start(cx, SRC, false, None);
    f.open_symbol(cx, &DEPOSIT);
    f.goto(cx, 10, 0);
    f.press(cx, "shift-alt-down");
    f.press(cx, "shift-alt-up");
    let text = f.editor(cx).read_with(cx, |s, _| s.text().to_string());
    assert_eq!(text.matches("balance += amount;").count(), 3);
    assert_eq!(f.visible(cx), Some(8..=13));
}

#[gpui_kit::test]
fn focusing_a_method_far_down_does_not_leave_the_view_scrolled(cx: &mut TestAppContext) {
    use std::fmt::Write as _;
    let mut src = String::from("public class Long {\n");
    for i in 0..200 {
        writeln!(src, "    void m{i}() {{\n    }}\n").expect("write");
    }
    src.push_str("}\n");
    let f = start(cx, src.leak(), false, None);
    f.frame(cx);
    let scroll = |cx: &mut TestAppContext| {
        f.frame(cx);
        f.editor(cx).read_with(cx, |s, _| s.scroll_y_f64())
    };
    f.open_symbol(cx, &["Long", "m199()"]);
    assert!(scroll(cx).abs() < 1., "after focus: {}", scroll(cx));
    // scrolling down cannot leave the member for the blank rows of the folded file
    f.editor(cx)
        .update(cx, |s, cx| s.set_scroll_y_f64(-100_000., cx));
    settle(cx);
    f.frame(cx);
    cx.update_window(f.window, |_, window, cx| window.simulate_next_frame(cx))
        .expect("window");
    assert!(scroll(cx).abs() < 1., "after wheel: {}", scroll(cx));
}

#[gpui_kit::test]
fn line_keys_edit_the_focused_method(cx: &mut TestAppContext) {
    let f = start(cx, SRC, false, None);
    f.open_symbol(cx, &DEPOSIT);
    f.goto(cx, 10, 0);
    let text = |cx: &mut TestAppContext| f.editor(cx).read_with(cx, |s, _| s.text().to_string());
    f.press(cx, "ctrl-/");
    assert!(text(cx).contains("// balance += amount;"));
    f.press(cx, "ctrl-/");
    assert_eq!(text(cx), SRC);
    f.press(cx, "alt-up");
    f.press(cx, "alt-down");
    assert_eq!(text(cx), SRC);
    f.press(cx, "ctrl-enter");
    f.press(cx, "ctrl-shift-k");
    assert_eq!(text(cx), SRC);
    assert_eq!(f.visible(cx), Some(8..=11));
}

#[gpui_kit::test]
fn half_typed_code_keeps_the_range_until_it_parses(cx: &mut TestAppContext) {
    let f = start(cx, SRC, false, None);
    f.open_symbol(cx, &DEPOSIT);
    f.goto(cx, 10, 0);
    // An unclosed `{` makes deposit swallow the methods below it.
    f.edit(cx, |s, w, cx| s.insert("        if (true) {\n", w, cx));
    assert_eq!(f.visible(cx), Some(8..=12));
    assert_eq!(f.name(cx).as_deref(), Some("deposit"));
    f.edit(cx, |s, w, cx| s.insert("        }\n", w, cx));
    assert_eq!(f.visible(cx), Some(8..=13));
}

#[gpui_kit::test]
fn banner_copies_the_whole_file(cx: &mut TestAppContext) {
    let f = start(cx, SRC, false, None);
    f.open_symbol(cx, &DEPOSIT);
    let copy = cx.read(|cx| {
        f.ws.read(cx).banner(&f.path).and_then(|b| {
            b.actions
                .iter()
                .find(|a| a.0 == "Copy file")
                .map(|a| a.2.clone())
        })
    });
    let copy = copy.expect("copy action");
    cx.update_window(f.window, |_, w, cx| copy(w, cx))
        .expect("window");
    let got = cx.read_from_clipboard().and_then(|c| c.text());
    assert_eq!(got.as_deref(), Some(SRC));
    assert_eq!(f.visible(cx), Some(8..=11)); // still focused
}
