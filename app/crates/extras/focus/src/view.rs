//! Status item: name of the focused member of the active document.

use fcard_core::Workspace;
use gpui_kit::{Context, IntoElement, ParentElement as _, Render, SharedString, Window, div};

use crate::state::Shared;

pub struct Status;

impl Render for Status {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let path = Workspace::global(cx)
            .read(cx)
            .active_document()
            .map(|d| d.path.clone());
        let name = path.and_then(|p| cx.global::<Shared>().0.borrow().name_of(&p));
        div().children(name.map(|n| SharedString::from(format!("\u{25CE} {n}"))))
    }
}
