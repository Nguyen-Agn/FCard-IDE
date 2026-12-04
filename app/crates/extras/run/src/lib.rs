//! Extra `run`: Run / Stop / Run Test buttons over the `TaskHost` contract (design 7.7).
//! The language extra builds the command (`run_spec`/`test_spec`); the terminal extra runs it.

use std::{cell::RefCell, collections::HashMap, path::PathBuf, rc::Rc, time::Duration};

use fcard_core::{
    Command, Extra, ExtraHost, Level, Slot, TaskId, TaskSpec, TaskState, Workspace, WorkspaceEvent,
    notify, task_host,
};
use fcard_logic::outline::SymbolPath;
use gpui_kit::{
    App, AppContext as _, Context, Entity, Global, IntoElement, ParentElement as _, Render,
    SharedString, Window, actions, div,
};

actions!(fcard_run, [RunMain, StopRun, RunTest]);

const POLL: Duration = Duration::from_millis(500);

#[derive(Default)]
struct State {
    task: Option<TaskId>,
    /// File of the last successful Run: the fallback target (saved in the session).
    last: Option<PathBuf>,
    /// Exit code of the last finished task.
    exit: Option<TaskState>,
    /// The symbol under the caret, from `LocationChanged`.
    symbol: Option<(PathBuf, SymbolPath)>,
    status: Option<Entity<Status>>,
}

struct Shared(Rc<RefCell<State>>);
impl Global for Shared {}

fn shared(cx: &App) -> Rc<RefCell<State>> {
    cx.global::<Shared>().0.clone()
}

fn has_host(cx: &App) -> bool {
    task_host(cx).is_some()
}

fn running(cx: &App) -> bool {
    cx.try_global::<Shared>()
        .is_some_and(|s| s.0.borrow().task.is_some())
}

struct Status;

impl Render for Status {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let st = shared(cx);
        let st = st.borrow();
        let text = match (st.task, st.exit) {
            (Some(_), _) => Some("\u{25B6} Run".to_owned()),
            (None, Some(TaskState::Exited(Some(code)))) => Some(format!("\u{25A0} {code}")),
            (None, Some(_)) => Some("\u{25A0} ?".to_owned()),
            (None, None) => None,
        };
        div().children(text.map(SharedString::from))
    }
}

/// Re-render the hub (button enablement) and the status item.
fn refresh(cx: &mut App) {
    Workspace::global(cx).update(cx, |_, cx| cx.notify());
    if let Some(status) = shared(cx).borrow().status.clone() {
        status.update(cx, |_, cx| cx.notify());
    }
}

/// Check the task every `POLL`, only while one runs (R2: no idle timer).
fn poll(cx: &mut App) {
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(POLL).await;
            if cx.update(tick) {
                break;
            }
        }
    })
    .detach();
}

/// True when there is nothing left to watch.
fn tick(cx: &mut App) -> bool {
    let st = shared(cx);
    let Some(id) = st.borrow().task else {
        return true;
    };
    let state = task_host(cx).map_or(TaskState::Gone, |h| h.state(id, cx));
    if state == TaskState::Running {
        return false;
    }
    {
        let mut st = st.borrow_mut();
        st.task = None;
        st.exit = Some(state);
    }
    refresh(cx);
    true
}

fn file_name(path: &std::path::Path) -> String {
    path.file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
}

/// Stop the running task, if any.
fn stop(cx: &mut App) {
    let id = shared(cx).borrow().task;
    if let (Some(id), Some(host)) = (id, task_host(cx)) {
        host.stop(id, cx);
    }
}

/// Run `spec` (stopping the running task first); `miss` is told to the user when there is none.
fn launch(
    found: Option<(PathBuf, TaskSpec)>,
    miss: &str,
    remember: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(host) = task_host(cx) else {
        return no_host(window, cx);
    };
    let Some((path, spec)) = found else {
        return notify(window, cx, Level::Info, miss.to_owned());
    };
    stop(cx);
    match host.run(spec, window, cx) {
        Ok(id) => {
            let st = shared(cx);
            let was_polling = st.borrow().task.is_some();
            {
                let mut st = st.borrow_mut();
                st.task = Some(id);
                st.exit = None;
                if remember {
                    st.last = Some(path);
                }
            }
            if !was_polling {
                poll(cx);
            }
            save(cx);
            refresh(cx);
        }
        Err(e) => notify(window, cx, Level::Error, format!("Cannot run: {e}")),
    }
}

fn save(cx: &mut App) {
    let last = shared(cx).borrow().last.clone();
    let map: HashMap<String, PathBuf> = last.into_iter().map(|p| ("last".to_owned(), p)).collect();
    let value = serde_json::to_value(map).unwrap_or_default();
    Workspace::global(cx).update(cx, |ws, cx| ws.set_extra_session("run", value, cx));
}

fn no_host(window: &mut Window, cx: &mut App) {
    notify(window, cx, Level::Warn, "Requires the terminal extra");
}

/// F5: the active file if runnable, else the remembered one.
fn run_main(window: &mut Window, cx: &mut App) {
    if !has_host(cx) {
        return no_host(window, cx);
    }
    let ws = Workspace::global(cx);
    let active = ws.read(cx).active_document().map(|d| d.path.clone());
    let last = shared(cx).borrow().last.clone();
    let Some(first) = active.clone().or_else(|| last.clone()) else {
        return;
    };
    let miss = format!("No main method in {}", file_name(&first));
    window
        .spawn(cx, async move |cx| {
            let mut found = None;
            let fallback = last.filter(|l| Some(l) != active.as_ref());
            for p in active.into_iter().chain(fallback) {
                let Ok(task) = cx.update(|_, cx| ws.read(cx).run_spec(&p, cx)) else {
                    return;
                };
                if let Some(spec) = task.await {
                    found = Some((p, spec));
                    break;
                }
            }
            cx.update(|window, cx| launch(found, &miss, true, window, cx))
                .ok();
        })
        .detach();
}

/// Ctrl+F5: the test under the caret.
fn run_test(window: &mut Window, cx: &mut App) {
    if !has_host(cx) {
        return no_host(window, cx);
    }
    let ws = Workspace::global(cx);
    let active = ws.read(cx).active_document().map(|d| d.path.clone());
    let target = shared(cx)
        .borrow()
        .symbol
        .clone()
        .filter(|(p, _)| Some(p) == active.as_ref());
    let Some((path, symbol)) = target else {
        return notify(window, cx, Level::Info, "Not a test");
    };
    window
        .spawn(cx, async move |cx| {
            let Ok(task) = cx.update(|_, cx| ws.read(cx).test_spec(&path, symbol, cx)) else {
                return;
            };
            let found = task.await.map(|s| (path, s));
            cx.update(|window, cx| launch(found, "Not a test", false, window, cx))
                .ok();
        })
        .detach();
}

/// Run `f` on the active window (deferred: the window is busy dispatching the action).
fn on_active(cx: &mut App, f: fn(&mut Window, &mut App)) {
    cx.defer(move |cx| {
        let window = cx.active_window().or_else(|| cx.windows().first().copied());
        if let Some(window) = window {
            window.update(cx, |_, window, cx| f(window, cx)).ok();
        }
    });
}

pub struct Run;

impl Extra for Run {
    fn id(&self) -> &'static str {
        "run"
    }

    fn activate(&self, host: &mut ExtraHost, cx: &mut App) -> anyhow::Result<()> {
        let saved: HashMap<String, PathBuf> = host.session();
        let state = State {
            last: saved.get("last").cloned(),
            ..State::default()
        };
        cx.set_global(Shared(Rc::new(RefCell::new(state))));
        let cmd = |id, action: Box<dyn gpui_kit::Action>, title, icon, key, col, enabled| Command {
            id,
            action,
            title,
            icon,
            default_key: Some(key),
            hub: Some((2, col)),
            enabled,
        };
        host.command(cmd(
            "run",
            Box::new(RunMain),
            "Run",
            "icons/play.svg",
            "f5",
            0,
            has_host,
        ));
        host.command(cmd(
            "run-stop",
            Box::new(StopRun),
            "Stop",
            "icons/square.svg",
            "shift-f5",
            1,
            running,
        ));
        host.command(cmd(
            "run-test",
            Box::new(RunTest),
            "Run Test",
            "icons/flask-conical.svg",
            "ctrl-f5",
            2,
            has_host,
        ));
        cx.on_action(|_: &RunMain, cx| on_active(cx, run_main));
        cx.on_action(|_: &StopRun, cx| stop(cx));
        cx.on_action(|_: &RunTest, cx| on_active(cx, run_test));
        host.view(Slot::Status, |_, cx| {
            let status = cx.new(|_| Status);
            shared(cx).borrow_mut().status = Some(status.clone());
            status.into()
        });
        host.on_event(|ev, _, cx| {
            if let WorkspaceEvent::LocationChanged(loc) = ev {
                let sym = loc.symbol.clone().map(|s| (loc.path.clone(), s));
                shared(cx).borrow_mut().symbol = sym;
            }
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests;
