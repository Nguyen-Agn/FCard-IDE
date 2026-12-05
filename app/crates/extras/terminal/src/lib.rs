//! Extra `terminal`: terminals in the Bottom slot and the `TaskHost` service (design 7.6).

mod keys;
mod paint;
mod palette;
mod view;

use std::rc::Rc;

use fcard_core::{
    Command, Extra, ExtraHost, Slot, TaskHost, TaskId, TaskSpec, TaskState, set_task_host,
};
use gpui_kit::{App, AppContext as _, Window, actions};

use view::{Handle, Terminals, focused_panel};

actions!(
    fcard_terminal,
    [NewTerminal, FocusTerminal, CopyTerminal, PasteTerminal]
);

const DEFAULT_SCROLLBACK: usize = 5000;

pub struct Terminal;

fn always(_: &App) -> bool {
    true
}

/// `terminal.scrollback` of settings.toml.
pub(crate) fn scrollback(s: &fcard_logic::config::Settings) -> usize {
    s.sections
        .get("terminal")
        .and_then(|t| t.get("scrollback"))
        .and_then(serde_json::Value::as_u64)
        .and_then(|n| usize::try_from(n).ok())
        .unwrap_or(DEFAULT_SCROLLBACK)
}

/// Run `f` on the terminal panel in the active window (deferred: the window is dispatching).
fn on_active(cx: &mut App, f: fn(&mut Terminals, &mut Window, &mut gpui_kit::Context<Terminals>)) {
    cx.defer(move |cx| {
        let window = cx.active_window().or_else(|| cx.windows().first().copied());
        let view = cx.try_global::<Handle>().map(|h| h.0.clone());
        if let (Some(window), Some(view)) = (window, view) {
            window
                .update(cx, |_, window, cx| {
                    view.update(cx, |t, cx| f(t, window, cx));
                })
                .ok();
        }
    });
}

fn new_terminal(t: &mut Terminals, window: &mut Window, cx: &mut gpui_kit::Context<Terminals>) {
    if let Err(e) = t.open_shell(cx) {
        log::warn!("cannot start a terminal: {e}");
    }
    window.focus(&t.focus, cx);
}

fn focus_terminal(t: &mut Terminals, window: &mut Window, cx: &mut gpui_kit::Context<Terminals>) {
    if t.is_empty() {
        new_terminal(t, window, cx);
    }
    window.focus(&t.focus, cx);
}

/// Offered through `fcard_core::task_host`; finds the panel when called.
struct Host;

impl Host {
    fn panel(cx: &App) -> Option<gpui_kit::Entity<Terminals>> {
        cx.try_global::<Handle>().map(|h| h.0.clone())
    }
}

impl TaskHost for Host {
    fn run(&self, spec: TaskSpec, _: &mut Window, cx: &mut App) -> anyhow::Result<TaskId> {
        let panel = Self::panel(cx).ok_or_else(|| anyhow::anyhow!("terminal panel not ready"))?;
        panel.update(cx, |t, cx| t.open(spec, true, cx))
    }

    fn stop(&self, id: TaskId, cx: &mut App) {
        if let Some(p) = Self::panel(cx) {
            p.read(cx).stop(id);
        }
    }

    fn state(&self, id: TaskId, cx: &App) -> TaskState {
        Self::panel(cx).map_or(TaskState::Gone, |p| p.read(cx).state(id))
    }
}

impl Extra for Terminal {
    fn id(&self) -> &'static str {
        "terminal"
    }

    fn activate(&self, host: &mut ExtraHost, cx: &mut App) -> anyhow::Result<()> {
        let settings = host.global_settings();
        let (lines, exclude) = (scrollback(&settings), settings.files_exclude.clone());
        let cmd = |id, action: Box<dyn gpui_kit::Action>, title, icon, key| Command {
            id,
            action,
            title,
            icon,
            default_key: Some(key),
            hub: None,
            enabled: always,
        };
        host.command(cmd(
            "terminal-new",
            Box::new(NewTerminal),
            "New Terminal",
            "icons/terminal.svg",
            "ctrl-shift-`",
        ));
        host.command(cmd(
            "terminal-focus",
            Box::new(FocusTerminal),
            "Focus Terminal",
            "icons/terminal.svg",
            "ctrl-`",
        ));
        host.command(cmd(
            "terminal-copy",
            Box::new(CopyTerminal),
            "Terminal: Copy",
            "icons/copy.svg",
            "ctrl-shift-c",
        ));
        host.command(cmd(
            "terminal-paste",
            Box::new(PasteTerminal),
            "Terminal: Paste",
            "icons/clipboard-paste.svg",
            "ctrl-shift-v",
        ));
        cx.on_action(|_: &NewTerminal, cx| on_active(cx, new_terminal));
        cx.on_action(|_: &FocusTerminal, cx| on_active(cx, focus_terminal));
        cx.on_action(|_: &CopyTerminal, cx| on_active(cx, |t, _, cx| t.copy(cx)));
        cx.on_action(|_: &PasteTerminal, cx| on_active(cx, |t, _, cx| t.paste(cx)));
        set_task_host(Rc::new(Host), cx);
        // While the panel has focus, typed keys go to the shell instead of the app's bindings
        // (a stopped propagation also skips the focused view's own key listeners, so write here).
        cx.intercept_keystrokes(|ev, window, cx| {
            let Some(view) = focused_panel(window, cx) else {
                return;
            };
            let k = &ev.keystroke;
            let m = view::mods_of(k.modifiers);
            if keys::reserved(&k.key, m) {
                return;
            }
            let sent = view.update(cx, |t, cx| t.key_down(&k.key, k.key_char.as_deref(), m, cx));
            if sent {
                cx.stop_propagation();
            }
        })
        .detach();
        host.view(Slot::Bottom, move |_, cx| {
            let view = cx.new(|cx| Terminals::new(lines, exclude, cx));
            cx.set_global(Handle(view.clone()));
            view.into()
        });
        host.on_event(|ev, _, cx| {
            let Some(view) = cx.try_global::<Handle>().map(|h| h.0.clone()) else {
                return;
            };
            view.update(cx, |t, cx| t.on_workspace(ev, cx));
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests;
