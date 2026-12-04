//! Extra `panel`: the class panel in the Right slot (design 7.4): attributes, functions, links.

mod view;

use fcard_core::{Extra, ExtraHost, Slot};
use gpui_kit::{App, AppContext as _};

use view::{Handle, PanelView};

pub struct Panel;

impl Extra for Panel {
    fn id(&self) -> &'static str {
        "panel"
    }

    fn activate(&self, host: &mut ExtraHost, _: &mut App) -> anyhow::Result<()> {
        let exclude = host.global_settings().files_exclude.clone();
        host.view(Slot::Right, move |_, cx| {
            let view = cx.new(|cx| PanelView::new(exclude, cx));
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
