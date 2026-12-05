//! Headless GPUI tests: scan a small project, follow the active file, open from a dot.

use std::time::Instant;

use fcard_core::{Boot, Workspace, open_workspace};
use fcard_logic::config::{Session, Settings};
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, TestAppContext};

use crate::{
    Graph,
    view::{GlobalHandle, GraphView, Handle},
};

struct Fx {
    window: AnyWindowHandle,
    ws: Entity<Workspace>,
    dir: tempfile::TempDir,
}

/// `A.java` uses `B`; `notes/plan.md` links `[[A]]`; `other.txt` stands alone.
fn start(cx: &mut TestAppContext) -> Fx {
    start_with(cx, false)
}

/// `restore`: come back through the saved session (project + `A.java` active) instead.
fn start_with(cx: &mut TestAppContext, restore: bool) -> Fx {
    let dir = tempfile::tempdir().expect("tempdir");
    fcard_io::fs::create_dir(&dir.path().join("notes")).expect("mkdir");
    for (n, t) in [
        ("A.java", "class A { B b; }"),
        ("B.java", "class B {}"),
        ("notes/plan.md", "# Plan\nSee [[A]].\n"),
        ("other.txt", "x"),
    ] {
        fcard_io::fs::create_file(&dir.path().join(n), t).expect("write");
    }
    if restore {
        // Ignored by rg but shown in the tree: must still be in the graph.
        fcard_io::fs::create_file(&dir.path().join(".ignore"), "*.java\n").expect("write");
    }
    let boot = Boot {
        settings: Settings::default(),
        session: if restore {
            Session {
                project: Some(dir.path().to_path_buf()),
                tabs: vec![dir.path().join("A.java")],
                active: Some(0),
                ..Session::default()
            }
        } else {
            Session::default()
        },
        notices: Vec::new(),
        extras: vec![Box::new(Graph)],
        open: (!restore).then(|| dir.path().to_path_buf()),
        start: Instant::now(),
        config_dir: dir.path().join(".cfg"),
        persist: false,
    };
    cx.update(gpui_kit::init);
    let (window, ws) = cx.update(|cx| open_workspace(cx, boot).expect("window"));
    cx.run_until_parked();
    Fx { window, ws, dir }
}

fn local(cx: &mut TestAppContext) -> Entity<GraphView> {
    cx.read(|cx| cx.global::<Handle>().0.clone())
}

fn global(cx: &mut TestAppContext) -> Entity<GraphView> {
    cx.read(|cx| cx.global::<GlobalHandle>().0.clone())
}

fn labels(v: &GraphView) -> Vec<String> {
    // The root folder carries the (random) temp dir name.
    let mut l: Vec<_> = v
        .shown
        .nodes
        .iter()
        .map(|n| match n.path.as_str() {
            "" => "/".to_owned(),
            _ => n.label.clone(),
        })
        .collect();
    l.sort();
    l
}

#[gpui_kit::test]
fn global_graph_has_every_file_and_link(cx: &mut TestAppContext) {
    let f = start(cx);
    global(cx).read_with(cx, |v, _| {
        // A.java and B.java are their classes; A's member b; folders: the root and `notes`.
        assert_eq!(labels(v), ["/", "A", "B", "b", "notes", "other", "plan"]);
        // Two links (A -> B, plan -> A) and six parent edges.
        assert_eq!(v.shown.edges.len(), 8);
        let root = v.shown.nodes.iter().find(|n| n.path.is_empty());
        let name = f
            .dir
            .path()
            .file_name()
            .map(|n| n.to_string_lossy().into_owned());
        assert_eq!(root.map(|n| n.label.clone()), name);
    });
}

#[gpui_kit::test]
fn local_graph_follows_the_active_file(cx: &mut TestAppContext) {
    let f = start(cx);
    let g = local(cx);
    // No file open: the project root is the center; a folder clicked becomes the center.
    let first = |cx: &mut TestAppContext| {
        g.read_with(cx, |v, _| v.shown.nodes.first().map(|n| n.path.clone()))
    };
    assert_eq!(first(cx).as_deref(), Some(""));
    let notes = g.read_with(cx, |v, _| {
        v.shown.nodes.iter().position(|n| n.path == "notes")
    });
    cx.update_window(f.window, |_, w, cx| {
        g.update(cx, |v, cx| v.click(notes.expect("notes"), 1, w, cx));
    })
    .expect("window");
    assert_eq!(first(cx).as_deref(), Some("notes"));
    let a = f.dir.path().join("A.java");
    cx.update_window(f.window, |_, w, cx| {
        f.ws.update(cx, |ws, cx| ws.open_path(a, w, cx));
    })
    .expect("window");
    cx.run_until_parked();
    g.read_with(cx, |v, _| {
        assert_eq!(v.shown.nodes.first().map(|n| n.label.as_str()), Some("A"));
        // Its type, the type it uses, the note linking it and its folder one hop out; the field,
        // B.java and the rest of the root folder two hops out.
        assert_eq!(labels(v), ["/", "A", "B", "b", "notes", "other", "plan"]);
    });
    // Clicking a dot makes it the center without opening anything; a double click opens it.
    let click = |cx: &mut TestAppContext, label: &str, count: usize| {
        let ix = g.read_with(cx, |v, _| {
            v.shown.nodes.iter().position(|n| n.label == label)
        });
        cx.update_window(f.window, |_, w, cx| {
            g.update(cx, |v, cx| v.click(ix.expect("node"), count, w, cx));
        })
        .expect("window");
        cx.run_until_parked();
    };
    let active = |cx: &mut TestAppContext| {
        cx.read(|cx| f.ws.read(cx).active_document().map(|d| d.path.clone()))
    };
    let tabs = |cx: &mut TestAppContext| cx.read(|cx| f.ws.read(cx).documents().len());
    let before = tabs(cx);
    click(cx, "B", 1);
    assert!(active(cx).is_some_and(|p| p.ends_with("A.java")));
    assert_eq!(tabs(cx), before);
    g.read_with(cx, |v, _| {
        assert_eq!(v.shown.nodes.first().map(|n| n.label.as_str()), Some("B"));
        // Walking shows one hop: what uses B and its folder, nothing beyond.
        assert_eq!(labels(v), ["/", "A", "B"]);
    });
    click(cx, "B", 2);
    assert!(active(cx).is_some_and(|p| p.ends_with("B.java")));
    g.read_with(cx, |v, _| {
        assert_eq!(v.shown.nodes.first().map(|n| n.label.as_str()), Some("B"));
    });
}

#[gpui_kit::test]
fn global_graph_is_a_center_tab(cx: &mut TestAppContext) {
    let f = start(cx);
    cx.update_window(f.window, |_, w, cx| {
        f.ws.update(cx, |ws, cx| ws.show_extra_tab(true, w, cx));
    })
    .expect("window");
    assert!(cx.read(|cx| f.ws.read(cx).extra_tab_shown()));
}

#[gpui_kit::test]
fn local_graph_centers_on_the_symbol_under_the_cursor(cx: &mut TestAppContext) {
    let f = start(cx);
    let a = f.dir.path().join("A.java");
    let g = local(cx);
    let loc = fcard_core::Location {
        path: a.clone(),
        line: 0,
        symbol: Some(vec!["A".into(), "b".into()]),
    };
    cx.update_window(f.window, |_, w, cx| {
        f.ws.update(cx, |ws, cx| ws.open_path(a, w, cx));
    })
    .expect("window");
    cx.run_until_parked();
    g.update(cx, |v, cx| v.locate(&loc, cx));
    g.read_with(cx, |v, _| {
        assert_eq!(v.shown.nodes.first().map(|n| n.label.as_str()), Some("b"));
    });
}

#[gpui_kit::test]
fn local_graph_shows_the_restored_file(cx: &mut TestAppContext) {
    let _f = start_with(cx, true);
    local(cx).read_with(cx, |v, _| {
        assert_eq!(
            v.shown.nodes.first().map(|n| n.path.as_str()),
            Some("A.java")
        );
    });
}

#[test]
fn plain_text_types_come_from_settings() {
    let dir = tempfile::tempdir().expect("tempdir");
    fcard_io::fs::create_dir(&dir.path().join(".hidden")).expect("mkdir");
    for n in [
        "data.csv",
        "notes.ORG",
        "logo.png",
        "a.txt",
        ".hidden/b.txt",
    ] {
        fcard_io::fs::create_file(&dir.path().join(n), "x").expect("write");
    }
    let labels = |text: &[String]| {
        let g = crate::model::scan(dir.path(), &[], text);
        let mut l: Vec<_> = g
            .nodes
            .iter()
            .filter(|n| !n.path.is_empty())
            .map(|n| n.path.clone())
            .collect();
        l.sort();
        l
    };
    let all = fcard_logic::graph::GraphSettings::default().text;
    // Prose by default; hidden folders never.
    assert_eq!(labels(&all), ["a.txt", "notes.ORG"]);
    assert_eq!(labels(&["csv".to_owned()]), ["data.csv"]);
}

#[gpui_kit::test]
fn search_lights_matching_dots_best_first(cx: &mut TestAppContext) {
    let f = start(cx);
    let g = global(cx);
    cx.update_window(f.window, |_, w, cx| {
        g.update(cx, |v, cx| {
            let input = v.search_box(w, cx);
            input.update(cx, |i, cx| i.set_value("plan", w, cx));
            v.find(true, cx);
        });
    })
    .expect("window");
    g.read_with(cx, |v, _| {
        let best = v.matches.first().and_then(|&ix| v.shown.nodes.get(ix));
        assert_eq!(best.map(|n| n.label.as_str()), Some("plan"));
    });
    cx.update_window(f.window, |_, w, cx| {
        g.update(cx, |v, cx| {
            let input = v.search_box(w, cx);
            input.update(cx, |i, cx| i.set_value("", w, cx));
            v.find(false, cx);
        });
    })
    .expect("window");
    assert!(g.read_with(cx, |v, _| v.matches.is_empty()));
}

#[gpui_kit::test]
fn legend_rows_filter_kinds_and_back(cx: &mut TestAppContext) {
    use fcard_logic::graph::NodeKind;
    let _f = start(cx);
    let g = global(cx);
    let all = g.read_with(cx, |v, _| labels(v));
    let kinds = [NodeKind::Folder, NodeKind::Other];
    g.update(cx, |v, cx| v.toggle_kinds(&kinds, cx));
    g.read_with(cx, |v, _| {
        assert_eq!(labels(v), ["A", "B", "b", "other", "plan"]);
    });
    g.update(cx, |v, cx| v.toggle_kinds(&kinds, cx));
    g.read_with(cx, |v, _| assert_eq!(labels(v), all));
}

#[gpui_kit::test]
fn language_filter_hides_its_files_and_their_nodes(cx: &mut TestAppContext) {
    let _f = start(cx);
    let g = global(cx);
    g.update(cx, |v, cx| v.toggle_lang("java", cx));
    g.read_with(cx, |v, _| {
        assert_eq!(labels(v), ["/", "notes", "other", "plan"]);
    });
}
