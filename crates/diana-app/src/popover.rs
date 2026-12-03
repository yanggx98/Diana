//! Unified surface styling for floating menus, popovers, and modal dialogs.
//!
//! Gives every floating layer consistent rounded corners, soft multi-layer drop shadows, and a
//! subtle hairline edge in dark mode so popovers lift cleanly off the page.

use std::time::Duration;

use gpui::{
    Animation, AnimationElement, AnimationExt, App, BoxShadow, ElementId, Hsla, Pixels, Styled,
    hsla, point, px,
};
use gpui_kit::component::ActiveTheme;

/// Outer corner radius for floating menus and toolbars.
pub const RADIUS: f32 = 10.0;
/// Outer corner radius for modal dialogs and large floating panels.
pub const DIALOG_RADIUS: f32 = 12.0;
/// Inner corner radius for highlighted items inside a popover (concentric with [`RADIUS`]).
pub const ITEM_RADIUS: f32 = 6.0;

/// Entrance duration for floating menus, popovers, and inline bars.
pub const POP_DURATION: Duration = Duration::from_millis(130);
/// Entrance duration for modal dialogs, search panel, and lightbox.
pub const DIALOG_DURATION: Duration = Duration::from_millis(150);

/// Cubic ease-out: crisp start with a soft landing, suited for popovers and dialogs.
pub fn ease_out_cubic(t: f32) -> f32 {
    let inv = 1.0 - t.clamp(0.0, 1.0);
    1.0 - inv * inv * inv
}

/// Soft border color for a floating surface (subtle light hairline in dark mode).
pub fn border_color(cx: &App) -> Hsla {
    if cx.theme().is_dark() {
        hsla(0.0, 0.0, 1.0, 0.11)
    } else {
        hsla(0.0, 0.0, 0.0, 0.09)
    }
}

/// Two-layer drop shadow for floating menus and toolbars.
pub fn menu_shadows(dark: bool) -> Vec<BoxShadow> {
    let (near, far) = if dark { (0.30, 0.48) } else { (0.06, 0.12) };
    vec![
        BoxShadow {
            color: hsla(0.0, 0.0, 0.0, near),
            offset: point(px(0.0), px(2.0)),
            blur_radius: px(6.0),
            spread_radius: px(0.0),
            inset: false,
        },
        BoxShadow {
            color: hsla(0.0, 0.0, 0.0, far),
            offset: point(px(0.0), px(10.0)),
            blur_radius: px(28.0),
            spread_radius: px(-4.0),
            inset: false,
        },
    ]
}

/// Slightly deeper two-layer drop shadow for modal dialogs and the vault search panel.
pub fn dialog_shadows(dark: bool) -> Vec<BoxShadow> {
    let (near, far) = if dark { (0.36, 0.56) } else { (0.08, 0.16) };
    vec![
        BoxShadow {
            color: hsla(0.0, 0.0, 0.0, near),
            offset: point(px(0.0), px(4.0)),
            blur_radius: px(10.0),
            spread_radius: px(0.0),
            inset: false,
        },
        BoxShadow {
            color: hsla(0.0, 0.0, 0.0, far),
            offset: point(px(0.0), px(16.0)),
            blur_radius: px(40.0),
            spread_radius: px(-6.0),
            inset: false,
        },
    ]
}

/// Applies the standard floating menu surface (rounded corners, subtle border, popover fill,
/// foreground color, and multi-layer drop shadow).
pub fn surface<E: Styled>(el: E, cx: &App) -> E {
    let t = cx.theme();
    let dark = t.is_dark();
    el.rounded(px(RADIUS))
        .border_1()
        .border_color(border_color(cx))
        .bg(t.popover)
        .text_color(t.popover_foreground)
        .shadow(menu_shadows(dark))
}

/// Applies the modal dialog / large panel surface.
pub fn dialog_surface<E: Styled>(el: E, cx: &App) -> E {
    let t = cx.theme();
    let dark = t.is_dark();
    el.rounded(px(DIALOG_RADIUS))
        .border_1()
        .border_color(border_color(cx))
        .bg(t.popover)
        .text_color(t.popover_foreground)
        .shadow(dialog_shadows(dark))
}

/// Animates an absolutely-positioned popover from `(x + dx, y + dy)` to `(x, y)` while fading in.
pub fn pop_in_at<E: Styled + AnimationExt + 'static>(
    el: E,
    id: impl Into<ElementId>,
    x: Pixels,
    y: Pixels,
    dx: Pixels,
    dy: Pixels,
) -> AnimationElement<E> {
    el.with_animation(
        id,
        Animation::new(POP_DURATION).with_easing(ease_out_cubic),
        move |el, delta| {
            el.left(x + dx * (1.0 - delta))
                .top(y + dy * (1.0 - delta))
                .opacity(delta)
        },
    )
}

/// Animates a flow-positioned or flex-centered surface (dialogs, search panel, lightbox frame)
/// sliding vertically by `dy` px into place while fading in.
pub fn pop_in_offset<E: Styled + AnimationExt + 'static>(
    el: E,
    id: impl Into<ElementId>,
    dy: f32,
    duration: Duration,
) -> AnimationElement<E> {
    el.relative().with_animation(
        id,
        Animation::new(duration).with_easing(ease_out_cubic),
        move |el, delta| el.top(px(dy * (1.0 - delta))).opacity(delta),
    )
}

/// Fades in a dimmed modal backdrop to `gpui::black().opacity(alpha)` without double-multiplying
/// child opacity.
pub fn backdrop_fade_in<E: Styled + AnimationExt + 'static>(
    el: E,
    id: impl Into<ElementId>,
    alpha: f32,
) -> AnimationElement<E> {
    el.with_animation(
        id,
        Animation::new(DIALOG_DURATION).with_easing(ease_out_cubic),
        move |el, delta| el.bg(gpui::black().opacity(alpha * delta)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ease_out_cubic_endpoints_and_fast_start() {
        assert_eq!(ease_out_cubic(0.0), 0.0);
        assert_eq!(ease_out_cubic(1.0), 1.0);
        assert_eq!(ease_out_cubic(-0.5), 0.0);
        assert_eq!(ease_out_cubic(1.5), 1.0);
        assert!(ease_out_cubic(0.25) > 0.5, "fast start");
        assert!(ease_out_cubic(0.75) > 0.95, "soft landing");
    }
}
