//! Headless GPUI tests with a fake `TaskHost` and a fake language extra.

use std::{
    cell::RefCell,
    collections::HashMap,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use fcard_core::{
    Boot, Extra, ExtraHost, Source, StructureProvider, TaskHost, TaskId, TaskSpec, TaskState,
    Workspace, open_workspace, set_task_host,
};
use fcard_logic::{
    config::{Session, Settings},
    outline::{Outline, TypeView, java},
};
use gpui_kit::{AnyWindowHandle, App, AppContext as _, Entity, TestAppContext, Window};

use crate::{RunMain, RunTest, StopRun, running};

const SRC: &str = "public class Account {\n    public void deposit(long a) {}\n}\n";

struct Lang;
impl StructureProvider for Lang {
    fn handles(&self, path: &Path) -> bool {
        path.extension().is_some_and(|e| e == "java")
    }
    fn outline(&self, text: &str, version: u64) -> Outline {
        java::outline(text, version)
    }
    fn type_view(&self, _: &str, _: &Outline, _: &[String]) -> Option<TypeView> {
        None
    }
    fn run_spec(&self, root: &Path, src: &Source<'_>) -> Option<TaskSpec> {
        let path = src.path;
        Some(spec("Run", root, path))
    }
    fn test_spec(&self, root: &Path, src: &Source<'_>, _: &[String]) -> Option<TaskSpec> {
        let path = src.path;
        Some(spec("Test", root, path))
    }
}

fn spec(title: &str, root: &Path, path: &Path) -> TaskSpec {
    TaskSpec {
        title: title.into(),
        program: "java".into(),
        args: vec![path.into()],
        cwd: root.into(),
        env: Vec::new(),
        reuse: true,
    }
}

struct LangExtra;
impl Extra for LangExtra {
    fn id(&self) -> &'static str {
        "lang"
    }
    fn activate(&self, host: &mut ExtraHost, _: &mut App) -> anyhow::Result<()> {
        host.structure_provider(Arc::new(Lang));
        Ok(())
    }
}

#[derive(Default)]
struct Fake {
    runs: RefCell<Vec<String>>,
    stops: RefCell<Vec<TaskId>>,
    states: RefCell<HashMap<TaskId, TaskState>>,
}

struct Host(Rc<Fake>);

impl TaskHost for Host {
    fn run(&self, spec: TaskSpec, _: &mut Window, _: &mut App) -> anyhow::Result<TaskId> {
        let mut runs = self.0.runs.borrow_mut();
        runs.push(spec.title);
        let id = runs.len() as TaskId;
        self.0.states.borrow_mut().insert(id, TaskState::Running);
        Ok(id)
    }
    fn stop(&self, id: TaskId, _: &mut App) {
        self.0.stops.borrow_mut().push(id);
        self.0
            .states
            .borrow_mut()
            .insert(id, TaskState::Exited(None));
    }
    fn state(&self, id: TaskId, _: &App) -> TaskState {
        self.0
            .states
            .borrow()
            .get(&id)
            .copied()
            .unwrap_or(TaskState::Gone)
    }
}

struct Term(Rc<Fake>);
impl Extra for Term {
    fn id(&self) -> &'static str {
        "term"
    }
    fn activate(&self, _: &mut ExtraHost, cx: &mut App) -> anyhow::Result<()> {
        set_task_host(Rc::new(Host(self.0.clone())), cx);
        Ok(())
    }
}

struct Fx {
    window: AnyWindowHandle,
    ws: Entity<Workspace>,
    fake: Rc<Fake>,
    _dir: tempfile::TempDir,
}

fn start(cx: &mut TestAppContext, with_host: bool) -> Fx {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("Account.java");
    fcard_io::fs::create_file(&path, SRC).expect("create");
    let fake = Rc::new(Fake::default());
    let mut extras: Vec<Box<dyn Extra>> = vec![Box::new(LangExtra), Box::new(crate::Run)];
    if with_host {
        extras.push(Box::new(Term(fake.clone())));
    }
    let boot = Boot {
        settings: Settings::default(),
        session: Session::default(),
        notices: Vec::new(),
        extras,
        open: Some(path),
        start: Instant::now(),
        config_dir: dir.path().join("config"),
        persist: false,
    };
    cx.update(gpui_kit::init);
    let (window, ws) = cx.update(|cx| open_workspace(cx, boot).expect("window"));
    settle(cx);
    Fx {
        window,
        ws,
        fake,
        _dir: dir,
    }
}

fn settle(cx: &mut TestAppContext) {
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(600));
    cx.run_until_parked();
}

impl Fx {
    fn dispatch(&self, cx: &mut TestAppContext, action: Box<dyn gpui_kit::Action>) {
        cx.update_window(self.window, |_, w, cx| w.dispatch_action(action, cx))
            .expect("window");
        settle(cx);
    }
    fn runs(&self) -> usize {
        self.fake.runs.borrow().len()
    }
}

#[gpui_kit::test]
fn f5_runs_once_second_f5_stops_first(cx: &mut TestAppContext) {
    let f = start(cx, true);
    assert!(!cx.read(running), "Stop disabled when idle");
    f.dispatch(cx, Box::new(RunMain));
    assert_eq!((f.runs(), f.fake.stops.borrow().len()), (1, 0));
    assert!(cx.read(running));
    f.dispatch(cx, Box::new(RunMain));
    assert_eq!(f.runs(), 2);
    assert_eq!(*f.fake.stops.borrow(), vec![1]);
    assert_eq!(
        f.fake.runs.borrow().first().map(String::as_str),
        Some("Run")
    );
    f.dispatch(cx, Box::new(StopRun));
    assert_eq!(*f.fake.stops.borrow(), vec![1, 2]);
    assert!(!cx.read(running), "poll saw the exit");
    let _ = &f.ws;
}

#[gpui_kit::test]
fn stop_when_idle_does_nothing(cx: &mut TestAppContext) {
    let f = start(cx, true);
    f.dispatch(cx, Box::new(StopRun));
    assert!(f.fake.stops.borrow().is_empty());
}

#[gpui_kit::test]
fn no_task_host_runs_nothing(cx: &mut TestAppContext) {
    let f = start(cx, false);
    f.dispatch(cx, Box::new(RunMain));
    f.dispatch(cx, Box::new(RunTest));
    assert_eq!(f.runs(), 0);
    assert!(!cx.read(running));
}

#[gpui_kit::test]
fn run_test_uses_test_spec(cx: &mut TestAppContext) {
    let f = start(cx, true);
    let path: PathBuf = cx.read(|cx| {
        f.ws.read(cx)
            .active_document()
            .map(|d| d.path.clone())
            .expect("active")
    });
    cx.update_window(f.window, |_, w, cx| {
        f.ws.update(cx, |ws, cx| {
            ws.open_symbol(path, vec!["Account".into(), "deposit(long)".into()], w, cx);
        });
    })
    .expect("window");
    settle(cx);
    f.dispatch(cx, Box::new(RunTest));
    assert_eq!(*f.fake.runs.borrow(), vec!["Test".to_owned()]);
}
