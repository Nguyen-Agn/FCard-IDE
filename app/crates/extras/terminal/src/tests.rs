//! Headless GPUI test: a task runs through `TaskHost`, reports its exit code, `reuse` replaces the tab.

use std::{
    sync::mpsc,
    time::{Duration, Instant},
};

use fcard_core::{Boot, TaskId, TaskSpec, TaskState, WorkspaceEvent, open_workspace, task_host};
use fcard_logic::config::{Session, Settings};
use gpui_kit::{AnyWindowHandle, AppContext as _, TestAppContext, test::TestWindowExt as _};

use crate::Terminal;

fn spec(script: &str, reuse: bool) -> TaskSpec {
    TaskSpec {
        title: "Run".into(),
        program: "sh".into(),
        args: vec!["-c".into(), script.into()],
        cwd: std::env::temp_dir(),
        env: vec![],
        reuse,
    }
}

fn run(cx: &mut TestAppContext, window: AnyWindowHandle, spec: TaskSpec) -> TaskId {
    cx.update_window(window, |_, window, cx| {
        let host = task_host(cx).expect("host");
        host.run(spec, window, cx)
    })
    .expect("window")
    .expect("run")
}

fn state(cx: &mut TestAppContext, id: TaskId) -> TaskState {
    cx.read(|cx| task_host(cx).expect("host").state(id, cx))
}

/// Let the pump task and the PTY thread talk until `done` holds.
fn wait(cx: &mut TestAppContext, done: impl Fn(&mut TestAppContext) -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    while !done(cx) {
        assert!(Instant::now() < end, "timed out");
        cx.executor().advance_clock(Duration::from_millis(20));
        cx.run_until_parked();
        let (_k, r) = mpsc::channel::<()>();
        r.recv_timeout(Duration::from_millis(20)).ok();
    }
}

#[gpui_kit::test]
fn tasks_report_state_and_reuse_replaces_the_tab(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("tmp");
    let boot = Boot {
        settings: Settings::default(),
        session: Session::default(),
        notices: Vec::new(),
        extras: vec![Box::new(Terminal)],
        open: None,
        start: Instant::now(),
        config_dir: dir.path().join("config"),
        persist: false,
    };
    // Real PTY threads wake the pump task: the deterministic scheduler must tolerate that.
    cx.executor().allow_parking();
    cx.update(gpui_kit::init);
    let (window, _ws) = cx.update(|cx| open_workspace(cx, boot).expect("window"));
    cx.run_until_parked();

    let first = run(cx, window, spec("exit 7", true));
    assert_ne!(state(cx, 999), TaskState::Running);
    wait(cx, |cx| state(cx, first) == TaskState::Exited(Some(7)));

    let second = run(cx, window, spec("sleep 7103", true));
    assert_eq!(state(cx, first), TaskState::Gone, "same title is reused");
    assert_eq!(state(cx, second), TaskState::Running);
    cx.update_window(window, |_, window, cx| window.render_frame(cx))
        .expect("window");

    cx.update(|cx| {
        let host = task_host(cx).expect("host");
        host.stop(second, cx);
    });
    wait(cx, |cx| matches!(state(cx, second), TaskState::Exited(_)));
}

#[gpui_kit::test]
fn another_project_gets_its_own_shell(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("tmp");
    let boot = Boot {
        settings: Settings::default(),
        session: Session::default(),
        notices: Vec::new(),
        extras: vec![Box::new(Terminal)],
        open: None,
        start: Instant::now(),
        config_dir: dir.path().join("config"),
        persist: false,
    };
    cx.executor().allow_parking();
    cx.update(gpui_kit::init);
    let (_window, _ws) = cx.update(|cx| open_workspace(cx, boot).expect("window"));
    cx.run_until_parked();
    let panel = cx.read(|cx| cx.global::<crate::Handle>().0.clone());
    let open = |cx: &mut TestAppContext, root: &std::path::Path| {
        let ev = WorkspaceEvent::ProjectOpened { root: root.into() };
        panel.update(cx, |t, cx| t.on_workspace(&ev, cx));
    };
    let running = |cx: &mut TestAppContext, id| state(cx, id) == TaskState::Running;
    open(cx, dir.path());
    open(cx, dir.path());
    assert!(running(cx, 1) && !running(cx, 2), "same folder: one shell");
    open(cx, &std::env::temp_dir());
    assert!(running(cx, 1) && running(cx, 2), "new folder: old tab kept");
}
