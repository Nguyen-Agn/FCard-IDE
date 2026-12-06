//! Extra `graph`: the project as an Obsidian-like link graph (design 7.5). The local graph (links
//! of the active file) lives in the left column; the global graph in a center tab.

mod model;
mod view;

use fcard_core::{Command, Extra, ExtraHost, Workspace, WorkspaceEvent};
use gpui_kit::{App, AppContext as _, actions};

use model::Model;
use view::{GlobalHandle, GraphView, Handle, Mode};

actions!(fcard_graph, [ToggleGraph, ToggleGlobal]);

pub struct Graph;

const TITLE: &str = "Graph";

fn always(_: &App) -> bool {
    true
}

/// Show the local graph in the left column (focused) or go back to the first view there (the
/// tree). Deferred: the window is dispatching.
fn toggle(cx: &mut App) {
    cx.defer(|cx| {
        let window = cx.active_window().or_else(|| cx.windows().first().copied());
        let Some((window, view)) = window.zip(cx.try_global::<Handle>().map(|h| h.0.clone()))
        else {
            return;
        };
        window
            .update(cx, |_, window, cx| {
                let ws = Workspace::global(cx);
                let show = ws.read(cx).left_shown() != Some(TITLE);
                let title = show
                    .then_some(TITLE)
                    .or_else(|| ws.read(cx).left_titles().next());
                if let Some(title) = title {
                    ws.update(cx, |ws, cx| ws.show_left(title, window, cx));
                }
                if show {
                    view.read(cx).focus.clone().focus(window, cx);
                }
            })
            .ok();
    });
}

/// Show the global graph tab (focused) or go back to the editor.
fn toggle_global(cx: &mut App) {
    cx.defer(|cx| {
        let window = cx.active_window().or_else(|| cx.windows().first().copied());
        let Some((window, view)) = window.zip(cx.try_global::<GlobalHandle>().map(|h| h.0.clone()))
        else {
            return;
        };
        window
            .update(cx, |_, window, cx| {
                let ws = Workspace::global(cx);
                let show = !ws.read(cx).extra_tab_shown();
                ws.update(cx, |ws, cx| ws.show_extra_tab(show, window, cx));
                if show {
                    view.read(cx).focus.clone().focus(window, cx);
                }
            })
            .ok();
    });
}

impl Extra for Graph {
    fn id(&self) -> &'static str {
        "graph"
    }

    fn activate(&self, host: &mut ExtraHost, cx: &mut App) -> anyhow::Result<()> {
        host.command(Command {
            id: "graph-toggle",
            action: Box::new(ToggleGraph),
            title: "Toggle Graph",
            icon: "icons/network.svg",
            default_key: Some("alt-g"),
            hub: Some((1, 3)),
            enabled: always,
        });
        host.command(Command {
            id: "graph-global",
            action: Box::new(ToggleGlobal),
            title: "Global Graph",
            icon: "icons/maximize-2.svg",
            default_key: Some("alt-shift-g"),
            hub: None,
            enabled: always,
        });
        cx.on_action(|_: &ToggleGraph, cx| toggle(cx));
        cx.on_action(|_: &ToggleGlobal, cx| toggle_global(cx));
        let exclude = host.global_settings().files_exclude.clone();
        let model = Model::new(host.settings(), exclude, cx);
        let m = model.clone();
        host.left_view(TITLE, "icons/network.svg", move |_, cx| {
            let view = cx.new(|cx| GraphView::new(Mode::Local, m, cx));
            cx.set_global(Handle(view.clone()));
            view.into()
        });
        let m = model.clone();
        host.center_tab(TITLE, "icons/network.svg", move |_, cx| {
            let view = cx.new(|cx| GraphView::new(Mode::Global, m, cx));
            cx.set_global(GlobalHandle(view.clone()));
            view.into()
        });
        host.on_event(move |ev, _, cx| {
            model.update(cx, |m, cx| m.on_event(ev, cx));
            if let WorkspaceEvent::LocationChanged(loc) = ev
                && let Some(local) = cx.try_global::<Handle>().map(|h| h.0.clone())
            {
                local.update(cx, |v, cx| v.locate(loc, cx));
            }
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests;
