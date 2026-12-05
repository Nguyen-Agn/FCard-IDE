//! Extra `search`: Ctrl+P in the Overlay slot (design 7.8): files, `@` symbols, `/` text, `>` commands.

mod view;

use fcard_core::{Command, Extra, ExtraHost, Slot};
use gpui_kit::{App, AppContext as _, KeyBinding, actions};

use view::{Handle, SearchView};

actions!(
    fcard_search,
    [
        OpenSearch,
        OpenCommands,
        CloseSearch,
        FindInFiles,
        GoToSymbol,
        GoToLine
    ]
);

pub struct Search;

fn always(_: &App) -> bool {
    true
}

/// Open the palette with `prefix` typed. Deferred: the window is busy dispatching the action.
fn show(prefix: &'static str, cx: &mut App) {
    cx.defer(move |cx| {
        let window = cx.active_window().or_else(|| cx.windows().first().copied());
        let Some((window, view)) = window.zip(cx.try_global::<Handle>().map(|h| h.0.clone()))
        else {
            return;
        };
        window
            .update(cx, |_, window, cx| {
                view.update(cx, |v, cx| v.show(prefix, window, cx));
            })
            .ok();
    });
}

impl Extra for Search {
    fn id(&self) -> &'static str {
        "search"
    }

    fn activate(&self, host: &mut ExtraHost, cx: &mut App) -> anyhow::Result<()> {
        host.command(Command {
            id: "search",
            action: Box::new(OpenSearch),
            title: "Go to File",
            icon: "icons/file-search.svg",
            default_key: Some("ctrl-p"),
            hub: Some((3, 0)),
            enabled: always,
        });
        host.command(Command {
            id: "search-commands",
            action: Box::new(OpenCommands),
            title: "Commands",
            icon: "icons/command.svg",
            default_key: Some("ctrl-shift-p"),
            hub: Some((3, 1)),
            enabled: always,
        });
        for (id, action, title, key) in [
            (
                "find-in-files",
                Box::new(FindInFiles) as Box<dyn gpui_kit::Action>,
                "Find in Files",
                "ctrl-shift-f",
            ),
            (
                "go-to-symbol",
                Box::new(GoToSymbol),
                "Go to Symbol",
                "ctrl-t",
            ),
            ("go-to-line", Box::new(GoToLine), "Go to Line", "ctrl-g"),
        ] {
            host.command(Command {
                id,
                action,
                title,
                icon: "icons/file-search.svg",
                default_key: Some(key),
                hub: None,
                enabled: always,
            });
        }
        cx.on_action(|_: &FindInFiles, cx| show("/", cx));
        cx.on_action(|_: &GoToSymbol, cx| show("@", cx));
        cx.on_action(|_: &GoToLine, cx| show(":", cx));
        cx.bind_keys([KeyBinding::new("escape", CloseSearch, Some("Search"))]);
        cx.on_action(|_: &OpenSearch, cx| show("", cx));
        cx.on_action(|_: &OpenCommands, cx| show(">", cx));
        host.view(Slot::Overlay, |window, cx| {
            let view = cx.new(|cx| SearchView::new(window, cx));
            cx.set_global(Handle(view.clone()));
            view.into()
        });
        host.on_event(|ev, _, cx| {
            if let Some(view) = cx.try_global::<Handle>().map(|h| h.0.clone()) {
                view.update(cx, |v, cx| v.on_event(ev, cx));
            }
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests;
