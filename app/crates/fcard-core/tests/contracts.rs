//! Contract tests CT1-CT5: verified facts V4-V9 about gpui-kit 0.12.0.
//! Re-run whenever gpui-kit is upgraded.
#![expect(
    clippy::expect_used,
    reason = "test fixture helpers; failing loudly is the point"
)]

use std::{cell::RefCell, rc::Rc};

use gpui_kit::{
    App, AppContext, Bounds, Context, Entity, IntoElement, KeyBinding, Pixels, Render, Task,
    TestAppContext, Window, WindowHandle, WindowOptions,
    base::Root,
    component::input::{
        CompletionProvider, DefinitionProvider, Editor, EditorState, FoldRange, InputEditsEvent,
        Rope, RopeExt,
    },
    div, point,
    prelude::*,
    px, size,
    test::TestWindowExt,
};
use lsp_types::{
    CompletionContext, CompletionResponse, LocationLink, Position, Range, ShowDocumentParams,
};

struct Host {
    state: Entity<EditorState>,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .child(Editor::new(&self.state).size_full())
    }
}

type Fixture = (WindowHandle<Root>, Entity<EditorState>);

fn editor(cx: &mut TestAppContext, setup: impl FnOnce(&mut EditorState)) -> Fixture {
    cx.update(gpui_kit::init);
    let bounds = Bounds {
        origin: point(Pixels::ZERO, Pixels::ZERO),
        size: size(px(800.), px(480.)),
    };
    let (window, view) = cx.update(|cx| {
        let (window, view) = gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(gpui_kit::WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            cx,
            |window, cx| {
                cx.new(|cx| Host {
                    state: cx.new(|cx| {
                        let mut state = EditorState::new(window, cx).language("plaintext");
                        setup(&mut state);
                        state
                    }),
                })
            },
        )
        .expect("open window");
        (window.downcast::<Root>().expect("Root"), view)
    });
    let state = cx.update(|cx| view.read(cx).state.clone());
    (window, state)
}

fn lines(n: usize) -> String {
    (0..n)
        .map(|i| format!("l{i}"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn hidden(state: &Entity<EditorState>, cx: &mut TestAppContext, n: usize) -> Vec<usize> {
    state.read_with(cx, |s, _| {
        (0..n)
            .filter(|l| s.display_map().is_buffer_line_hidden(*l))
            .collect()
    })
}

/// CT1 (V5): fold keeps first and last line, needs a candidate, an edit touching the
/// fold removes it, a fold after the edit shifts; two folds focus a..=b (design 6.3).
#[gpui_kit::test]
fn ct1_fold_semantics(cx: &mut TestAppContext) {
    let (win, state) = editor(cx, |_| {});
    cx.update_window(win.into(), |_, window, cx| {
        state.update(cx, |s, cx| {
            s.set_value(lines(12), window, cx);
            // needs a candidate
            assert!(!s.set_folded(2, true, cx));
            s.apply_highlighter_fold_candidates(
                vec![FoldRange::new(2, 6), FoldRange::new(8, 11)],
                cx,
            );
            assert!(s.set_folded(2, true, cx));
        });
        window.render_frame(cx);
    })
    .expect("window");
    // first (2) and last (6) lines stay visible, only the middle hides
    assert_eq!(hidden(&state, cx, 12), vec![3, 4, 5]);

    // fold after the edit shifts: insert a line at line 0 -> fold 8..11 moves to 9..12
    cx.update_window(win.into(), |_, window, cx| {
        state.update(cx, |s, cx| {
            s.set_folded(8, true, cx);
        });
        window.click(("input", state.entity_id()), cx);
        window.press("ctrl-home", cx);
        window.press("enter", cx);
    })
    .expect("window");
    let folds = state.read_with(cx, |s, _| s.display_map().folded_ranges().to_vec());
    // The edit at line 0 is before both folds, so both survive shifted by one line.
    assert_eq!(folds, vec![FoldRange::new(3, 7), FoldRange::new(9, 12)]);

    // an edit touching a folded range removes that fold (and its candidate)
    cx.update_window(win.into(), |_, window, cx| {
        state.update(cx, |s, cx| {
            s.set_cursor_position(Position::new(3, 0), window, cx);
        });
        window.input("x", cx);
    })
    .expect("window");
    let folds = state.read_with(cx, |s, _| s.display_map().folded_ranges().to_vec());
    assert_eq!(
        folds,
        vec![FoldRange::new(9, 12)],
        "only the touched fold is removed"
    );
}

/// `CT1b` (design 6.3 step 3): folds (0,a) and (b,n) leave only line 0 and a..=b visible.
#[gpui_kit::test]
fn ct1b_focus_by_two_folds(cx: &mut TestAppContext) {
    let (win, state) = editor(cx, |_| {});
    let n = 12;
    cx.update_window(win.into(), |_, window, cx| {
        state.update(cx, |s, cx| {
            s.set_value(lines(n), window, cx);
            s.apply_highlighter_fold_candidates(
                vec![FoldRange::new(0, 4), FoldRange::new(8, n)],
                cx,
            );
            assert!(s.set_folded(0, true, cx));
            assert!(s.set_folded(8, true, cx));
        });
        window.render_frame(cx);
    })
    .expect("window");
    // (b, n) with n == line_count: the end line is one past the buffer, so the whole
    // tail b+1.. is hidden. Lines 0 and a..=b remain.
    assert_eq!(hidden(&state, cx, n), vec![1, 2, 3, 9, 10, 11]);
}

struct Probe(Rc<RefCell<Vec<&'static str>>>);

impl CompletionProvider for Probe {
    fn completions(
        &self,
        _: &Rope,
        _: usize,
        _: CompletionContext,
        _: &mut Window,
        _: &mut App,
    ) -> Task<anyhow::Result<CompletionResponse>> {
        self.0.borrow_mut().push("completions");
        Task::ready(Ok(CompletionResponse::Array(vec![])))
    }

    fn is_completion_trigger(&self, _: usize, new_text: &str, _: &mut App) -> bool {
        !new_text.is_empty()
    }
}

/// CT2 (V8): `completions()` runs synchronously inside key handling, before the
/// `InputEditsEvent` subscriber sees the edit.
#[gpui_kit::test]
fn ct2_completion_before_edit_event(cx: &mut TestAppContext) {
    let log = Rc::new(RefCell::new(Vec::new()));
    let probe = Rc::new(Probe(log.clone()));
    let (win, state) = editor(cx, |s| s.lsp_mut().completion_provider = Some(probe));
    let _sub = cx.update(|cx| {
        let log = log.clone();
        cx.subscribe(&state, move |_, _: &InputEditsEvent, _| {
            log.borrow_mut().push("edits");
        })
    });
    cx.update_window(win.into(), |_, window, cx| {
        window.click(("input", state.entity_id()), cx);
        window.input("p", cx);
    })
    .expect("window");
    cx.run_until_parked();
    assert_eq!(*log.borrow(), vec!["completions", "edits"]);
}

/// CT3 (V6): `Position.character` counts Unicode chars, not UTF-16 units.
#[gpui_kit::test]
fn ct3_position_counts_chars(cx: &mut TestAppContext) {
    let (win, state) = editor(cx, |_| {});
    // emoji: 4 bytes, 2 UTF-16 units, 1 char. CJK: 3 bytes, 1 UTF-16 unit, 1 char.
    let text = "\u{1F600}a\u{4E2D}b";
    cx.update_window(win.into(), |_, window, cx| {
        state.update(cx, |s, cx| s.set_value(text, window, cx));
    })
    .expect("window");
    state.read_with(cx, |s, _| {
        assert_eq!(s.text().offset_to_position(4), Position::new(0, 1)); // utf16 would be 2
        assert_eq!(s.text().offset_to_position(5), Position::new(0, 2)); // utf16 would be 3
        assert_eq!(s.text().offset_to_position(8), Position::new(0, 3)); // utf16 would be 4
        assert_eq!(s.text().position_to_offset(&Position::new(0, 3)), 8);
    });
}

/// CT4 (V9): CRLF is kept as-is and a BOM stays in the text.
#[gpui_kit::test]
fn ct4_crlf_and_bom_kept(cx: &mut TestAppContext) {
    let (win, state) = editor(cx, |_| {});
    let text = "\u{FEFF}a\r\nb\r\n";
    cx.update_window(win.into(), |_, window, cx| {
        state.update(cx, |s, cx| s.set_value(text, window, cx));
    })
    .expect("window");
    state.read_with(cx, |s, _| {
        assert_eq!(s.value().as_ref(), text);
        assert!(s.value().starts_with('\u{FEFF}'));
        assert_eq!(s.text().len(), text.len());
    });
    // the caret treats \r\n as one newline: from end of "a" (offset 4), Right skips both
    cx.update_window(win.into(), |_, window, cx| {
        window.click(("input", state.entity_id()), cx);
        state.update(cx, |s, cx| s.set_selected_range(4..4, cx));
        window.press("right", cx);
    })
    .expect("window");
    assert_eq!(state.read_with(cx, |s, _| s.cursor()), 6);
}

struct Defs;

impl DefinitionProvider for Defs {
    fn definitions(
        &self,
        _: &Rope,
        _: usize,
        _: &mut Window,
        _: &mut App,
    ) -> Task<anyhow::Result<Vec<LocationLink>>> {
        Task::ready(Ok(vec![LocationLink {
            origin_selection_range: None,
            target_uri: "fixture:///target".parse().expect("uri"),
            target_range: Range::new(Position::new(0, 0), Position::new(0, 4)),
            target_selection_range: Range::new(Position::new(0, 1), Position::new(0, 3)),
        }]))
    }
}

/// CT5 (V4): `ShowDocumentHandler` intercepts go-to-definition navigation.
#[gpui_kit::test]
fn ct5_show_document_intercepts_goto(cx: &mut TestAppContext) {
    let shown: Rc<RefCell<Vec<ShowDocumentParams>>> = Rc::default();
    let sink = shown.clone();
    let (win, state) = editor(cx, |s| {
        s.lsp_mut().definition_provider = Some(Rc::new(Defs));
        s.lsp_mut().show_document = Some(Rc::new(move |p, _, _| {
            sink.borrow_mut().push(p.clone());
            true
        }));
    });
    cx.update(|cx| {
        cx.bind_keys([KeyBinding::new(
            "f12",
            gpui_kit::component::input::GoToDefinition,
            Some("Input"),
        )]);
    });
    cx.update_window(win.into(), |_, window, cx| {
        state.update(cx, |s, cx| s.set_value("source target", window, cx));
        window.click(("input", state.entity_id()), cx);
        state.update(cx, |s, cx| s.set_selected_range(6..6, cx));
        window.press("f12", cx);
    })
    .expect("window");
    cx.run_until_parked();
    let shown = shown.borrow();
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].uri.as_str(), "fixture:///target");
    // handler returned true: the editor did not move the caret itself
    assert_eq!(state.read_with(cx, |s, _| s.selected_range()), 6..6);
}
