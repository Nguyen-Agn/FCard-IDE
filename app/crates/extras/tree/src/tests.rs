//! Headless GPUI tests: listing, refresh after `FilesChanged`, rename of an open file, K1.

use std::{path::Path, sync::Arc, time::Instant};

use fcard_core::{Boot, Workspace, WorkspaceEvent, open_workspace};
use fcard_io::{fs, watch::FsChange};
use fcard_logic::config::{Session, Settings};
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, TestAppContext};

use crate::{
    Tree,
    view::{Handle, Job, Op, TreeView},
};

struct Fx {
    window: AnyWindowHandle,
    ws: Entity<Workspace>,
    dir: tempfile::TempDir,
}

fn start(cx: &mut TestAppContext, settings: Settings, seed: impl FnOnce(&Path)) -> Fx {
    let dir = tempfile::tempdir().expect("tempdir");
    seed(dir.path());
    let boot = Boot {
        settings,
        session: Session::default(),
        notices: Vec::new(),
        extras: vec![Box::new(Tree)],
        open: Some(dir.path().to_path_buf()),
        start: Instant::now(),
        config_dir: dir.path().join(".cfg"),
        persist: false,
    };
    cx.update(gpui_kit::init);
    let (window, ws) = cx.update(|cx| open_workspace(cx, boot).expect("window"));
    cx.run_until_parked();
    Fx { window, ws, dir }
}

fn view(cx: &mut TestAppContext) -> Entity<TreeView> {
    cx.read(|cx| cx.global::<Handle>().0.clone())
}

fn ids(cx: &mut TestAppContext) -> Vec<String> {
    let v = view(cx);
    cx.read(|cx| v.read(cx).visible_ids(cx))
}

fn names(cx: &mut TestAppContext) -> Vec<String> {
    let root = view(cx);
    let _ = root;
    ids(cx)
        .into_iter()
        .map(|i| {
            i.rsplit('/')
                .find(|s| !s.is_empty())
                .unwrap_or("")
                .to_owned()
        })
        .collect()
}

#[gpui_kit::test]
fn lists_root_dirs_first(cx: &mut TestAppContext) {
    let f = start(cx, Settings::default(), |d| {
        fs::create_file(&d.join("b.txt"), "").expect("f");
        fs::create_file(&d.join("a.txt"), "").expect("f");
        fs::create_dir(&d.join("zdir")).expect("d");
        fs::create_dir(&d.join("Adir")).expect("d");
    });
    assert_eq!(names(cx), ["Adir", "zdir", "a.txt", "b.txt"]);
    drop(f);
}

#[gpui_kit::test]
fn new_file_appears_after_files_changed(cx: &mut TestAppContext) {
    let f = start(cx, Settings::default(), |_| {});
    let p = f.dir.path().join("new.txt");
    fs::create_file(&p, "").expect("create");
    let ev = WorkspaceEvent::FilesChanged(Arc::from([FsChange::Created(p)]));
    let v = view(cx);
    cx.update(|cx| v.update(cx, |v, cx| v.on_event(&ev, cx)));
    cx.run_until_parked();
    assert_eq!(names(cx), ["new.txt"]);
}

#[gpui_kit::test]
fn rename_keeps_open_document(cx: &mut TestAppContext) {
    let f = start(cx, Settings::default(), |d| {
        fs::create_file(&d.join("a.txt"), "hi\n").expect("f");
    });
    let old = f.dir.path().join("a.txt");
    let o = old.clone();
    cx.update_window(f.window, |_, w, cx| {
        f.ws.update(cx, |ws, cx| ws.open_path(o, w, cx));
    })
    .expect("window");
    cx.run_until_parked();
    let v = view(cx);
    let job = Job::new(Op::Rename, old.clone(), "b.txt");
    cx.update_window(f.window, |_, w, cx| {
        v.update(cx, |_, cx| TreeView::apply(job, w, cx));
    })
    .expect("window");
    cx.run_until_parked();
    let new = f.dir.path().join("b.txt");
    let (has_old, has_new) = cx.read(|cx| {
        let ws = f.ws.read(cx);
        (ws.document(&old).is_some(), ws.document(&new).is_some())
    });
    assert!(!has_old && has_new, "open document follows the rename");
    assert_eq!(names(cx), ["b.txt"]);
}

#[gpui_kit::test]
fn disabled_tree_is_not_started(cx: &mut TestAppContext) {
    let mut s = Settings::default();
    s.extras_disabled.push("tree".into());
    let _f = start(cx, s, |_| {});
    assert!(cx.read(|cx| cx.try_global::<Handle>().is_none()), "K1");
}

#[gpui_kit::test]
fn escape_cancels_the_prompt(cx: &mut TestAppContext) {
    let f = start(cx, Settings::default(), |_| {});
    let v = view(cx);
    let root = f.dir.path().to_path_buf();
    cx.update_window(f.window, |_, w, cx| {
        v.update(cx, |v, cx| v.begin(Op::NewFile, root, w, cx));
    })
    .expect("window");
    cx.run_until_parked();
    assert!(v.read_with(cx, |v, _| v.prompting()));
    cx.simulate_keystrokes(f.window, "escape");
    cx.run_until_parked();
    assert!(!v.read_with(cx, |v, _| v.prompting()));
}

#[gpui_kit::test]
fn clicking_elsewhere_cancels_the_prompt(cx: &mut TestAppContext) {
    let f = start(cx, Settings::default(), |_| {});
    let v = view(cx);
    let root = f.dir.path().to_path_buf();
    cx.update_window(f.window, |_, w, cx| {
        w.activate_window();
        v.update(cx, |v, cx| v.begin(Op::Rename, root, w, cx));
    })
    .expect("window");
    cx.run_until_parked();
    assert!(v.read_with(cx, |v, _| v.prompting()));
    let other = cx.update(|cx| cx.focus_handle());
    cx.update_window(f.window, |_, w, cx| other.focus(w, cx))
        .expect("window");
    cx.run_until_parked();
    assert!(!v.read_with(cx, |v, _| v.prompting()));
}
