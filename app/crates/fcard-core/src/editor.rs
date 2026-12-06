//! Editor host: tab strip, change banner, one editor per document, status bar.

use std::{path::Path, rc::Rc};

use gpui_kit::{
    AnimationExt as _, App, ClickEvent, Context, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
    component::{
        ActiveTheme as _, Icon, IconName, Sizable as _, Size,
        button::{Button, ButtonVariants as _},
        h_flex,
        input::Editor,
        tooltip::Tooltip,
        v_flex,
    },
    div,
    prelude::*,
    px, rems,
};

use crate::motion::{Highlight, appear, fade};
use crate::{
    documents::{Disk, Document},
    hub,
    workspace::{ROW_REM, Workspace},
};

/// Extra banner buttons (focus: eye icons): icon 10.5px, ~15% over xsmall's 9px.
const BANNER_BUTTON: f32 = 14.0;

/// Tab close button side (the icon is three quarters of it).
const CLOSE_BUTTON: f32 = 18.0;

/// What a banner button runs.
pub type BannerAction = Rc<dyn Fn(&mut Window, &mut App)>;

/// A strip above the editor from an extra: an icon and a short text (e.g. `eye-off` "12"), the
/// whole message as its tooltip, and icon buttons (tooltip, `icons/<name>.svg`, action).
#[derive(Clone)]
pub struct Banner {
    pub icon: &'static str,
    pub text: SharedString,
    pub tooltip: SharedString,
    pub actions: Vec<(SharedString, &'static str, BannerAction)>,
}

/// Parent directory name of `path`, when another path in `paths` has the same file name.
fn clash_dir(path: &Path, paths: &[&Path]) -> Option<String> {
    let name = path.file_name()?;
    let clash = paths
        .iter()
        .any(|p| *p != path && p.file_name() == Some(name));
    let dir = path.parent()?.file_name()?;
    clash.then(|| dir.to_string_lossy().into_owned())
}

fn tab_label(doc: &Document) -> String {
    let dirty = if doc.is_dirty() { "\u{25CF} " } else { "" };
    let gone = if doc.disk == Disk::Deleted {
        " (Deleted)"
    } else {
        ""
    };
    format!("{dirty}{}{gone}", doc.name())
}

impl Workspace {
    pub(crate) fn render_center(
        &mut self,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        // Scroll the active tab into view once per change (the extra tab is child 0).
        let offset = usize::from(self.extra_tab.is_some());
        let target = if self.extensions_shown() {
            Some(offset + self.docs.len())
        } else if self.extra_tab_shown {
            Some(0)
        } else {
            self.active.map(|ix| ix + offset)
        };
        if self.tab_scrolled != target {
            self.tab_scrolled = target;
            if let Some(child) = target {
                self.tab_scroll.scroll_to_item(child);
            }
        }
        let muted = cx.theme().muted_foreground;
        let shown = self.extra_tab.as_ref().filter(|_| self.extra_tab_shown);
        let body = match self.active.and_then(|ix| self.docs.get(ix)) {
            _ if self.extensions_shown() && self.page == crate::workspace::Page::Settings => {
                self.render_settings(cx).into_any_element()
            }
            _ if self.extensions_shown() => self.render_extensions(cx).into_any_element(),
            _ if let Some((_, _, view)) = shown => view.clone().into_any_element(),
            Some(doc) if doc.is_ready() => v_flex()
                .size_full()
                .children(Self::render_banner(doc, cx))
                .children(Self::render_extra_banner(doc, cx))
                .child(
                    Self::editor_keys(doc, cx).child(
                        Editor::new(&doc.state)
                            .readonly(doc.virtual_doc)
                            .bordered(false)
                            .rounded_none()
                            .rounded_b_lg()
                            .size_full(),
                    ),
                )
                .into_any_element(),
            Some(_) => div()
                .p_4()
                .text_color(muted)
                .child("Loading\u{2026}")
                .into_any_element(),
            None => div()
                .p_4()
                .text_color(muted)
                .child(if self.root().is_some() {
                    "Open a file from the tree"
                } else {
                    "Open a folder with Ctrl+O"
                })
                .into_any_element(),
        };
        v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(self.render_tab_bar(cx))
            .child(div().flex_1().min_h_0().child(body))
    }

    /// Drawn inside a rounded card: GPUI clips to rectangles, so the bar rounds its own top.
    fn render_tab_bar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let (border, bar_bg) = (theme.border, theme.tab_bar);
        let tabs = self.render_tabs(cx);
        let extra_tab = self.render_extra_tab(cx);
        let extensions_tab = self.render_extensions_tab(cx);
        h_flex()
            .h(rems(ROW_REM))
            .flex_none()
            .min_w_0()
            .px_2()
            .rounded_t_lg()
            .bg(bar_bg)
            .border_b_1()
            .border_color(border)
            .child(
                h_flex()
                    .id("tab-strip")
                    .size_full()
                    .min_w_0()
                    .overflow_x_scroll()
                    .track_scroll(&self.tab_scroll)
                    .children(extra_tab)
                    .children(tabs)
                    .children(extensions_tab),
            )
    }

    /// The extra's own tab (e.g. the global graph), styled like a document tab.
    fn render_extra_tab(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let (title, icon) = self.extra_tab.as_ref().map(|t| (t.0, t.1))?;
        let theme = cx.theme();
        let (border, active_bg, primary) = (theme.border, theme.tab_active, theme.primary);
        let shown = self.extra_tab_shown;
        Some(
            h_flex()
                .id("extra-tab")
                .h_full()
                .flex_none()
                .px_2()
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
                .child(Icon::default().path(icon).small())
                .tooltip(move |window, cx| Tooltip::new(title).build(window, cx))
                .on_click(cx.listener(|ws, _: &ClickEvent, window, cx| {
                    ws.show_extra_tab(true, window, cx);
                })),
        )
    }

    fn render_tabs(&self, cx: &mut Context<Self>) -> Vec<impl IntoElement + use<>> {
        let theme = cx.theme();
        let (border, active_bg, bar_bg) = (theme.border, theme.tab_active, theme.tab_bar);
        let (primary, muted) = (theme.primary, theme.muted_foreground);
        let paths: Vec<&Path> = self.docs.iter().map(|d| d.path.as_path()).collect();
        self.docs
            .iter()
            .enumerate()
            .map(|(ix, doc)| {
                let path = doc.path.clone();
                let selected = self.active == Some(ix) && !self.extensions_shown();
                let dir = clash_dir(&doc.path, &paths);
                h_flex()
                    .id(("tab", ix))
                    .group("tab")
                    .h_full()
                    .flex_none()
                    .pl_2()
                    .pr_0p5()
                    .gap_1()
                    .items_center()
                    .whitespace_nowrap()
                    .relative()
                    .border_r_1()
                    .border_color(border)
                    .bg(if selected { active_bg } else { bar_bg })
                    .child(SharedString::from(tab_label(doc)))
                    .children(dir.map(|d| div().text_color(muted).child(SharedString::from(d))))
                    .when(selected, |d| {
                        d.child(
                            div()
                                .absolute()
                                .bottom_0()
                                .left_0()
                                .right_0()
                                .h(px(2.))
                                .bg(primary),
                        )
                    })
                    .child(
                        div()
                            .when(!selected, |d| {
                                d.invisible().group_hover("tab", Styled::visible)
                            })
                            .child(
                                // Nearly the full tab height: an easy target, not a 10px one.
                                Button::new(("close", ix))
                                    .ghost()
                                    .with_size(Size::Size(px(CLOSE_BUTTON)))
                                    .icon(Icon::new(IconName::Close))
                                    .on_click(cx.listener(
                                        move |ws, _: &ClickEvent, window, cx| {
                                            cx.stop_propagation();
                                            ws.close_tab(&path, window, cx);
                                        },
                                    )),
                            ),
                    )
                    .on_click(cx.listener(move |ws, _: &ClickEvent, window, cx| {
                        ws.activate(ix, true, window, cx);
                    }))
            })
            .collect()
    }

    /// The left column: a `Tree | Graph` switch bar (when there is more than one view) over the
    /// view shown.
    pub(crate) fn render_left(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let (_, _, view) = self.left.get(self.left_shown).or(self.left.first())?;
        let theme = cx.theme();
        let (border, active_bg, primary) = (theme.border, theme.list_active, theme.primary);
        let buttons: Vec<_> = self
            .left
            .iter()
            .enumerate()
            .map(|(ix, &(title, icon, _))| {
                let switch = cx.listener(move |ws, _: &ClickEvent, window, cx| {
                    ws.show_left(title, window, cx);
                });
                // Same cell and button as the hub below.
                let button = Button::new(("left", ix))
                    .ghost()
                    .with_size(Size::Size(px(hub::BUTTON)))
                    .size_full()
                    .icon(Icon::default().path(icon))
                    .tooltip(title)
                    .when(ix == self.left_shown, |b| b.text_color(primary))
                    .on_click(switch);
                // The cell behind fades hover, press and selection, like the hub's.
                let cell = div()
                    .id(("left-cell", ix))
                    .size(px(hub::CELL))
                    .flex_none()
                    .rounded_md()
                    .child(button);
                (ix, cell, ix == self.left_shown)
            })
            .collect();
        let buttons: Vec<_> = buttons
            .into_iter()
            .map(|(ix, cell, selected)| {
                let look = Highlight {
                    color: active_bg,
                    selected,
                };
                fade(("left-fade", ix), cell, look, window, cx)
            })
            .collect();
        let bar = (buttons.len() > 1).then(|| {
            h_flex()
                .h(px(hub::CELL))
                .justify_center()
                .flex_none()
                .border_b_1()
                .border_color(border)
                .children(buttons)
        });
        Some(
            v_flex()
                .size_full()
                .children(bar)
                .child(div().flex_1().min_h_0().child(view.clone())),
        )
    }

    /// Show the left-column view registered under `title` (no-op when there is none) and focus
    /// the editor; a view that wants focus takes it after.
    pub fn show_left(&mut self, title: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.left.iter().position(|(t, _, _)| *t == title) else {
            return;
        };
        self.left_shown = ix;
        if let Some(doc) = self.active_document() {
            doc.state.update(cx, |s, cx| s.focus(window, cx));
        }
        cx.notify();
    }

    /// Titles of the left-column views, in switch-bar order.
    pub fn left_titles(&self) -> impl Iterator<Item = &'static str> + use<'_> {
        self.left.iter().map(|(t, _, _)| *t)
    }

    /// Title of the left-column view shown, if any.
    pub fn left_shown(&self) -> Option<&'static str> {
        self.left.get(self.left_shown).map(|(t, _, _)| *t)
    }

    fn render_extra_banner(doc: &Document, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let banner = doc.banner.clone()?;
        let actions = banner
            .actions
            .into_iter()
            .enumerate()
            .map(|(ix, (tip, icon, run))| {
                Button::new(("extra-banner", ix))
                    .ghost()
                    .with_size(Size::Size(px(BANNER_BUTTON)))
                    .icon(Icon::default().path(icon))
                    .tooltip(tip)
                    .on_click(move |_, window, cx| run(window, cx))
            });
        let info = Button::new("extra-banner-info")
            .ghost()
            .with_size(Size::Size(px(BANNER_BUTTON)))
            .icon(Icon::default().path(banner.icon))
            .label(banner.text)
            .tooltip(banner.tooltip);
        Some(
            h_flex()
                .flex_none()
                .px_1()
                .gap_0p5()
                .items_center()
                .bg(cx.theme().secondary)
                .child(info)
                .children(actions)
                .with_animation("extra-banner-in", appear(), Styled::opacity),
        )
    }

    /// "Changed on disk: Reload / Keep mine" (design 6.6).
    fn render_banner(doc: &Document, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        if doc.disk != Disk::Changed {
            return None;
        }
        let (reload, keep) = (doc.path.clone(), doc.path.clone());
        Some(
            h_flex()
                .flex_none()
                .px_3()
                .py_1()
                .gap_3()
                .items_center()
                .bg(cx.theme().warning)
                .child("Changed on disk:")
                .child(
                    Button::new("banner-reload")
                        .label("Reload")
                        .xsmall()
                        .on_click(
                            cx.listener(move |_, _, window, cx| Self::reload(&reload, window, cx)),
                        ),
                )
                .child(
                    Button::new("banner-keep")
                        .label("Keep mine")
                        .xsmall()
                        .on_click(
                            cx.listener(move |_, _, window, cx| Self::keep_mine(&keep, window, cx)),
                        ),
                ),
        )
    }

    /// Extras' status items on the left; core items (line:col, LF/CRLF) on the right.
    pub(crate) fn render_status(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let doc = self.active_document().filter(|d| d.is_ready());
        let pos = doc.map(|d| d.state.read(cx).cursor_position());
        let eol = doc.map(|d| if d.format.crlf { "CRLF" } else { "LF" });
        h_flex()
            .h(rems(ROW_REM))
            .flex_none()
            .px_2()
            .justify_between()
            .text_xs()
            .child(h_flex().gap_3().children(self.status.clone()))
            .child(
                h_flex()
                    .gap_3()
                    .children(pos.map(|p| format!("Ln {}, Col {}", p.line + 1, p.character + 1)))
                    .children(eol),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clash_dir_only_for_equal_names() {
        let (a, b, c) = (
            Path::new("/p/.fcard/settings.json"),
            Path::new("/p/settings.json"),
            Path::new("/p/x.rs"),
        );
        let all = [a, b, c];
        assert_eq!(clash_dir(a, &all).as_deref(), Some(".fcard"));
        assert_eq!(clash_dir(c, &all), None);
    }
}
