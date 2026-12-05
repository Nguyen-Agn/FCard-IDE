//! Short fades for hover, press and selection highlights instead of snapping. The element keeps
//! its id while it fades (so clicks and tooltips inside are not reset), and the platform's
//! reduce-motion setting makes the change instant.

use std::time::{Duration, Instant};

use gpui_kit::{
    Animation, AnyElement, App, Div, ElementId, Hsla, InteractiveElement as _, IntoElement,
    MouseButton, Stateful, StatefulInteractiveElement as _, Styled as _, Window,
    prelude::FluentBuilder as _,
};

const FADE: Duration = Duration::from_millis(160);
/// Share of the highlight color shown on hover (selection and press show all of it).
const HOVER: f32 = 0.55;

#[derive(Clone, Copy, Default)]
struct Fade {
    hovered: bool,
    pressed: bool,
    /// Highlight level the running fade starts from and goes to (0..=1).
    from: f32,
    to: f32,
    since: Option<Instant>,
}

/// One-shot entrance (ease-out), for content that just appeared.
#[must_use]
pub fn appear() -> Animation {
    Animation::new(FADE).with_easing(|t| level(0., 1., t))
}

/// Where a highlight should be.
fn target(selected: bool, hovered: bool, pressed: bool) -> f32 {
    if selected || pressed {
        1.
    } else if hovered {
        HOVER
    } else {
        0.
    }
}

/// Level `t` (0..=1, cubic ease-out) of the way from `from` to `to`.
fn level(from: f32, to: f32, t: f32) -> f32 {
    let e = 1. - (1. - t.clamp(0., 1.)).powi(3);
    from + (to - from) * e
}

/// The highlight [`fade`] puts behind an element.
#[derive(Clone, Copy)]
pub struct Highlight {
    pub color: Hsla,
    /// Shown fully (else only on hover and press).
    pub selected: bool,
}

/// `el` on a background that fades in and out: fully when selected or pressed, partly on
/// hover. `id` keys the fade state: unique among siblings, like `el`'s own id.
pub fn fade(
    id: impl Into<ElementId>,
    el: Stateful<Div>,
    Highlight { color, selected }: Highlight,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let state = window.use_keyed_state(id, cx, |_, _| Fade::default());
    let now = *state.read(cx);
    let goal = target(selected, now.hovered, now.pressed);
    let still = cx.reduce_motion();
    let t = |s: &Fade| {
        s.since
            .filter(|_| !still)
            .map_or(1., |at| at.elapsed().as_secs_f32() / FADE.as_secs_f32())
    };
    if (goal - now.to).abs() > f32::EPSILON {
        // Start from where the running fade is, so a quick in-and-out does not jump.
        let shown = level(now.from, now.to, t(&now));
        state.update(cx, |s, _| {
            (s.from, s.to, s.since) = (shown, goal, Some(Instant::now()));
        });
    }
    let s = *state.read(cx);
    let progress = t(&s);
    if progress < 1. {
        window.request_animation_frame();
    }
    let alpha = level(s.from, s.to, progress);
    let (hover, press, release) = (state.clone(), state.clone(), state);
    el.when_some((alpha > 0.).then_some(alpha), |el, a| {
        el.bg(color.opacity(a))
    })
    .on_hover(move |h, _, cx| {
        hover.update(cx, |s, cx| {
            s.hovered = *h;
            s.pressed &= *h;
            cx.notify();
        });
    })
    .on_mouse_down(MouseButton::Left, move |_, _, cx| {
        press.update(cx, |s, cx| {
            s.pressed = true;
            cx.notify();
        });
    })
    .on_mouse_up(MouseButton::Left, move |_, _, cx| {
        release.update(cx, |s, cx| {
            s.pressed = false;
            cx.notify();
        });
    })
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_and_press_beat_hover() {
        assert!((target(true, false, false) - 1.).abs() < f32::EPSILON);
        assert!((target(false, true, true) - 1.).abs() < f32::EPSILON);
        assert!((target(false, true, false) - HOVER).abs() < f32::EPSILON);
        assert!(target(false, false, false).abs() < f32::EPSILON);
    }

    #[test]
    fn level_eases_from_start_to_goal() {
        assert!((level(0.2, 1., 0.) - 0.2).abs() < 1e-6);
        assert!((level(0.2, 1., 1.) - 1.).abs() < 1e-6);
        assert!((level(0.2, 1., 7.) - 1.).abs() < 1e-6);
        let mid = level(0., 1., 0.5);
        assert!(mid > 0.5 && mid < 1.);
    }
}
