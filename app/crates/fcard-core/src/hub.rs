//! The button hub, drawn only from the command registry (design 5.1, U3).

use gpui_kit::{
    App, IntoElement, ParentElement as _, SharedString, Styled as _, Window,
    component::{
        ActiveTheme as _, Disableable as _, Icon, Sizable as _, Size,
        button::{Button, ButtonCustomVariant, ButtonVariants as _},
        h_flex,
    },
    div,
    prelude::*,
    px,
};

use crate::{commands::Commands, contracts::Command};

/// Side of one hub cell (also the left-column switch buttons).
pub(crate) const CELL: f32 = 32.0;
/// Hub icon buttons; the icon is three quarters of this.
pub(crate) const BUTTON: f32 = 20.0;
/// Narrowest the hub (and so the right column) gets: four cells.
pub const HUB_WIDTH: f32 = CELL * 4.0;
/// Most rows the hub shows; more scroll.
const MAX_ROWS: f32 = 4.0;

/// Hub buttons in `(group, position)` order, wrapping to the column width.
pub fn render_hub(commands: &Commands, window: &mut Window, cx: &mut App) -> impl IntoElement {
    let mut items: Vec<&Command> = commands.items.iter().filter(|c| c.hub.is_some()).collect();
    items.sort_by_key(|c| c.hub);
    let accent = cx.theme().accent;
    let cells: Vec<_> = items
        .into_iter()
        .map(|c| {
            let tip = match commands.key_of(c.id) {
                Some(key) => format!("{} ({key})", c.title),
                None => c.title.to_owned(),
            };
            let id = SharedString::from(format!("hub-cell-{}", c.id));
            let cell = div()
                .id(id.clone())
                .size(px(CELL))
                .flex_none()
                .rounded_md()
                .child(hub_button(c, tip, cx));
            let look = crate::motion::Highlight {
                color: accent,
                selected: false,
            };
            crate::motion::fade(id, cell, look, window, cx)
        })
        .collect();
    h_flex()
        .id("hub")
        .w_full()
        .flex_none()
        // Height follows the wrapped rows; the 1 px is the top border.
        .max_h(px(CELL * MAX_ROWS + 1.))
        .flex_wrap()
        .content_start()
        .items_start()
        .overflow_y_scroll()
        .bg(cx.theme().sidebar)
        .border_t_1()
        .border_color(cx.theme().border)
        .children(cells)
}

fn hub_button(c: &Command, tip: String, cx: &App) -> impl IntoElement {
    let action = c.action.boxed_clone();
    let enabled = (c.enabled)(cx);
    // The cell behind fades the hover; the button only tints its icon.
    let look = ButtonCustomVariant::new(cx).hover_foreground(cx.theme().primary);
    Button::new(SharedString::from(format!("hub-{}", c.id)))
        .icon(Icon::default().path(c.icon))
        .custom(look)
        .with_size(Size::Size(px(BUTTON)))
        .size_full()
        .tooltip(tip)
        .disabled(!enabled)
        .when(!enabled, |b| b.opacity(0.35))
        .on_click(move |_, window: &mut Window, cx| {
            window.dispatch_action(action.boxed_clone(), cx);
        })
}

#[cfg(test)]
mod tests {
    #[test]
    fn core_hub_commands_have_icons() {
        for c in crate::commands::core_commands() {
            assert!(c.hub.is_none() || c.icon.starts_with("icons/"), "{}", c.id);
        }
    }
}
