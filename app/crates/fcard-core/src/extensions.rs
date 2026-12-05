//! The Extensions tab: turn languages on or off and install their servers.

use fcard_io::fs;
use fcard_logic::{config::with_disabled, text::TextFormat};
use gpui_kit::{
    App, AppContext as _, Context, Entity, ParentElement as _, SharedString, Styled as _, Window,
    component::{
        ActiveTheme as _, Icon, Sizable as _,
        button::{Button, ButtonVariants},
        h_flex, v_flex,
    },
    div,
    prelude::*,
    px,
};
use std::sync::Arc;

use crate::{
    contracts::{Package, TaskSpec, task_host},
    notify::{Level, notify},
    workspace::Workspace,
};

impl Workspace {
    /// Open (or switch to) the Extensions tab in the center.
    pub fn show_extensions(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.autosave_active(window, cx);
        self.extra_tab_shown = false;
        self.extensions = Some(true);
        self.focus.focus(window, cx); // so Ctrl+W closes this tab, not types in the editor
        cx.notify();
    }

    pub fn extensions_shown(&self) -> bool {
        self.extensions == Some(true)
    }

    /// Another tab is taking over; this one stays in the strip.
    pub(crate) fn hide_extensions(&mut self) {
        if self.extensions.is_some() {
            self.extensions = Some(false);
        }
    }

    pub(crate) fn close_extensions(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.extensions = None;
        if let Some(doc) = self.active_document() {
            doc.editor().update(cx, |s, cx| s.focus(window, cx));
        }
        cx.notify();
    }

    /// The tab in the strip, with its close button.
    pub(crate) fn render_extensions_tab(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let shown = self.extensions?;
        let theme = cx.theme();
        let (border, active_bg, primary) = (theme.border, theme.tab_active, theme.primary);
        Some(
            h_flex()
                .id("extensions-tab")
                .h_full()
                .flex_none()
                .pl_2()
                .pr_0p5()
                .gap_1()
                .items_center()
                .border_r_1()
                .border_color(border)
                .relative()
                .when(shown, |d| {
                    d.bg(active_bg).child(
                        div()
                            .absolute()
                            .bottom_0()
                            .left_0()
                            .right_0()
                            .h(px(2.))
                            .bg(primary),
                    )
                })
                .child("Extensions")
                .child(
                    Button::new("extensions-close")
                        .ghost()
                        .xsmall()
                        .icon(Icon::default().path("icons/x.svg"))
                        .on_click(cx.listener(|ws, _, window, cx| {
                            cx.stop_propagation();
                            ws.close_extensions(window, cx);
                        })),
                )
                .on_click(cx.listener(|ws, _, window, cx| ws.show_extensions(window, cx))),
        )
    }

    /// The page shown in the center while the tab is selected.
    pub(crate) fn render_extensions(&self, cx: &mut Context<Self>) -> gpui_kit::Div {
        let ws = cx.entity();
        let rows: Vec<_> = self
            .packages
            .iter()
            .map(|&(id, package)| row(&ws, (id, self.is_enabled(id)), package, cx))
            .collect();
        v_flex()
            .size_full()
            .p_4()
            .gap_2()
            .items_center()
            .child(v_flex().w_full().max_w(px(560.)).gap_2().children(rows))
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child("Turning a language on or off applies when FCard restarts."),
            )
    }

    fn is_enabled(&self, id: &str) -> bool {
        !self.settings.extras_disabled.iter().any(|d| d == id)
    }

    /// Flip `id` in `extras.disabled` and write settings.json.
    pub(crate) fn toggle_extension(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut settings = (*self.settings).clone();
        if self.is_enabled(id) {
            settings.extras_disabled.push(id.to_owned());
        } else {
            settings.extras_disabled.retain(|d| d != id);
        }
        let ids = settings.extras_disabled.clone();
        self.settings = Arc::new(settings);
        cx.notify();
        let (dir, path) = (self.config_dir.clone(), self.settings_path());
        let task = cx.background_spawn(async move {
            fs::create_dir(&dir).ok(); // fails harmlessly when it exists
            let (old, format, stamp) = match fs::load(&path) {
                Ok(l) => (l.text, l.format, Some(l.stamp)),
                Err(_) => (String::new(), TextFormat::default(), None),
            };
            let text = with_disabled(&old, &ids).map_err(|e| e.message)?;
            fs::save(&path, &text, format, stamp)
                .map(|_| ())
                .map_err(|e| e.to_string())
        });
        cx.spawn_in(window, async move |_, cx| {
            let Err(e) = task.await else { return };
            let msg = format!("Extensions not saved to settings.json: {e}");
            cx.update(|window, cx| notify(window, cx, Level::Warn, msg))
                .ok();
        })
        .detach();
    }

    /// Run the package's install command in a task terminal.
    fn install_server(&self, package: Package, window: &mut Window, cx: &mut App) {
        let (Some((program, args)), Some(host)) = (package.install, task_host(cx)) else {
            return;
        };
        let spec = TaskSpec {
            title: format!("Install {}", package.server),
            program: program.into(),
            args: args.iter().map(Into::into).collect(),
            // The project folder: a per-project toolchain is then respected.
            cwd: self.root().unwrap_or(&self.config_dir).to_path_buf(),
            env: Vec::new(),
            reuse: true,
        };
        if let Err(e) = host.run(spec, window, cx) {
            notify(window, cx, Level::Error, format!("Install failed: {e}"));
        }
    }
}

/// `Title  server        [Install] [On]`
fn row(
    ws: &Entity<Workspace>,
    (id, on): (&'static str, bool),
    package: Package,
    cx: &App,
) -> gpui_kit::Div {
    let (toggle_ws, install_ws) = (ws.clone(), ws.clone());
    let toggle = Button::new(SharedString::from(format!("ext-toggle-{id}")))
        .small()
        .label(if on { "On" } else { "Off" })
        .when(on, ButtonVariants::primary)
        .on_click(move |_, window, cx| {
            toggle_ws.update(cx, |ws, cx| ws.toggle_extension(id, window, cx));
        });
    let install = package
        .install
        .filter(|_| task_host(cx).is_some())
        .map(|_| {
            Button::new(SharedString::from(format!("ext-install-{id}")))
                .small()
                .ghost()
                .label("Install / update")
                .on_click(move |_, window, cx| {
                    install_ws.update(cx, |ws, cx| ws.install_server(package, window, cx));
                })
        });
    h_flex()
        .gap_2()
        .items_center()
        .child(div().w_16().child(package.title))
        .child(
            div()
                .flex_1()
                .text_color(cx.theme().muted_foreground)
                .child(package.server),
        )
        .children(install)
        .child(toggle)
}
