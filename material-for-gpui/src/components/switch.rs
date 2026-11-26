use gpui::{App, CursorStyle, ElementId, IntoElement, RenderOnce, Window, div, prelude::*, px};

use crate::animation::{duration, lerp, lerp_color, transition};
use crate::interaction::focusable;
use crate::theme::{ActiveTheme, shape, state};

type ChangeHandler = Box<dyn Fn(&bool, &mut Window, &mut App) + 'static>;

/// Material 3 switch. Controlled: pass `checked` and update it in `on_change`.
#[derive(IntoElement)]
pub struct Switch {
    id: ElementId,
    checked: bool,
    disabled: bool,
    on_change: Option<ChangeHandler>,
}

impl Switch {
    pub fn new(id: impl Into<ElementId>, checked: bool) -> Self {
        Self {
            id: id.into(),
            checked,
            disabled: false,
            on_change: None,
        }
    }
    pub fn disabled(mut self, d: bool) -> Self {
        self.disabled = d;
        self
    }
    pub fn on_change(mut self, f: impl Fn(&bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Box::new(f));
        self
    }
}

impl RenderOnce for Switch {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = cx.theme().colors.clone();
        let on = self.checked;
        let dis = self.disabled;

        // (track, track border, thumb) for the off and on states
        let colors = |on: bool| match (on, dis) {
            (true, false) => (c.primary, c.primary, c.on_primary),
            (false, false) => (c.surface_container_highest, c.outline, c.outline),
            (true, true) => (
                c.on_surface.opacity(state::DISABLED_CONTAINER),
                c.on_surface.opacity(state::DISABLED_CONTAINER),
                c.surface,
            ),
            (false, true) => (
                c.surface_container_highest.opacity(state::DISABLED_CONTENT),
                c.on_surface.opacity(state::DISABLED_CONTAINER),
                c.on_surface.opacity(state::DISABLED_CONTENT),
            ),
        };

        // 0.0 = off, 1.0 = on; everything below is interpolated from this one value
        let p = transition(
            (self.id.clone(), "anim"),
            if on { 1.0 } else { 0.0 },
            duration::MEDIUM,
            window,
            cx,
        );
        let (track_off, border_off, thumb_off) = colors(false);
        let (track_on, border_on, thumb_on) = colors(true);
        let (track, track_border, thumb) = (
            lerp_color(track_off, track_on, p),
            lerp_color(border_off, border_on, p),
            lerp_color(thumb_off, thumb_on, p),
        );

        // Inner box is 48x28 (52x32 minus the 2px border). The thumb grows 16 -> 24 and
        // travels from 6px to 22px from the inner left edge, staying vertically centered.
        let thumb_size = lerp(16.0, 24.0, p);
        let thumb_left = lerp(6.0, 22.0, p);
        let next = !on;

        let mut el = div()
            .id(self.id)
            .relative()
            .flex_none()
            .w(px(52.0))
            .h(px(32.0))
            .rounded(shape::FULL)
            .border_2()
            .border_color(track_border)
            .bg(track)
            .child(
                div()
                    .absolute()
                    .top(px((28.0 - thumb_size) / 2.0))
                    .left(px(thumb_left))
                    .size(px(thumb_size))
                    .rounded(shape::FULL)
                    .bg(thumb),
            );

        if dis {
            el = el.cursor(CursorStyle::OperationNotAllowed);
        } else {
            el = focusable(el.cursor_pointer(), vec![], cx);
            if let Some(h) = self.on_change {
                el = el.on_click(move |_, w, cx| h(&next, w, cx));
            }
        }
        el
    }
}
