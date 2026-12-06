//! Notifications and choice dialogs.

use std::rc::Rc;

use crate::workspace::Workspace;
use gpui_kit::{
    App, Context, ParentElement as _, SharedString, Styled as _, WeakEntity, Window,
    component::{
        ActiveTheme as _, WindowExt as _,
        button::{Button, ButtonVariants as _},
        dialog::DialogFooter,
        notification::Notification,
    },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Info,
    Warn,
    Error,
}

/// A message collected before the window exists.
pub type Notice = (Level, String);

pub fn notify(window: &mut Window, cx: &mut App, level: Level, text: impl Into<SharedString>) {
    let text = text.into();
    let note = match level {
        Level::Info => Notification::info(text),
        Level::Warn => Notification::warning(text),
        Level::Error => Notification::error(text),
    };
    window.push_notification(note, cx);
}

type Run = Rc<dyn Fn(&mut Window, &mut App)>;

/// One button of a dialog; the dialog closes before `run` is called.
pub struct Choice {
    pub label: &'static str,
    pub run: Run,
}

impl Choice {
    pub fn new(label: &'static str, run: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        Self {
            label,
            run: Rc::new(run),
        }
    }

    /// A button that acts on the workspace (if it still exists).
    pub(crate) fn act(
        label: &'static str,
        ws: &WeakEntity<Workspace>,
        f: impl Fn(&mut Workspace, &mut Window, &mut Context<Workspace>) + 'static,
    ) -> Self {
        let ws = ws.clone();
        Self::new(label, move |window, cx| {
            ws.update(cx, |w, cx| f(w, window, cx)).ok();
        })
    }

    /// Closing the dialog is the answer (Cancel).
    pub fn dismiss(label: &'static str) -> Self {
        Self::new(label, |_, _| {})
    }
}

pub fn ask(window: &mut Window, cx: &mut App, title: String, body: String, choices: Vec<Choice>) {
    window.open_dialog(cx, move |dialog, _, cx| {
        let buttons = choices.iter().enumerate().map(|(i, c)| {
            let run = c.run.clone();
            let button = Button::new(c.label)
                .label(c.label)
                .on_click(move |_, window, cx| {
                    window.close_dialog(cx);
                    run(window, cx);
                });
            if i == 0 { button.primary() } else { button }
        });
        // Solid: the theme's `tokens.background` is the translucent window layer.
        dialog
            .bg(cx.theme().background)
            .title(title.clone())
            .child(body.clone())
            .footer(DialogFooter::new().children(buttons))
    });
}
