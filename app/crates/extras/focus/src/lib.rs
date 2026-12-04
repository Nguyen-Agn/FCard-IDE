//! Extra `focus`: show one member of a file, the buffer stays whole (design 6.3, 7.3).

mod state;
mod view;

use std::{cell::RefCell, collections::HashMap, rc::Rc};

use fcard_core::{Command, Extra, ExtraHost, Slot, Workspace};
use gpui_kit::{App, AppContext as _, Context, Window, actions};

use state::{Shared, State, with_state};

actions!(fcard_focus, [ToggleFocus, ExitFocus]);

pub struct Focus;

fn always(_: &App) -> bool {
    true
}

type Run = fn(&mut State, &mut Workspace, &mut Window, &mut Context<Workspace>);

/// Run `f` on the workspace in the active window. Deferred: the window is busy dispatching the action.
fn on_active(cx: &mut App, f: Run) {
    cx.defer(move |cx| {
        let window = cx.active_window().or_else(|| cx.windows().first().copied());
        if let Some(window) = window {
            window
                .update(cx, |_, window, cx| with_state(window, cx, f))
                .ok();
        }
    });
}

impl Extra for Focus {
    fn id(&self) -> &'static str {
        "focus"
    }

    fn activate(&self, host: &mut ExtraHost, cx: &mut App) -> anyhow::Result<()> {
        let remembered: HashMap<String, Vec<String>> = host.session();
        cx.set_global(Shared(Rc::new(RefCell::new(State::new(remembered)))));
        let cmd = |id, action: Box<dyn gpui_kit::Action>, title, icon, key, hub| Command {
            id,
            action,
            title,
            icon,
            default_key: Some(key),
            hub,
            enabled: always,
        };
        let toggle = Box::new(ToggleFocus);
        host.command(cmd(
            "focus-toggle",
            toggle,
            "Toggle Focus/File",
            "icons/crosshair.svg",
            "alt-f",
            Some((1, 2)),
        ));
        // The editor's own Esc (popups, completion, search, extra cursors) runs first and
        // propagates only when it has nothing to close, so this binding needs no key context.
        host.command(cmd(
            "focus-exit",
            Box::new(ExitFocus),
            "Exit Focus",
            "icons/log-out.svg",
            "escape",
            None,
        ));
        cx.on_action(|_: &ToggleFocus, cx| on_active(cx, State::toggle));
        cx.on_action(|_: &ExitFocus, cx| on_active(cx, State::exit));
        host.view(Slot::Status, |_, cx| cx.new(|_| view::Status).into());
        host.on_event(|ev, window, cx| {
            with_state(window, cx, |st, ws, window, cx| {
                st.on_event(ws, ev, window, cx);
            });
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests;
