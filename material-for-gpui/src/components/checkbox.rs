use gpui::{App, CursorStyle, ElementId, IntoElement, RenderOnce, Window, div, prelude::*, px};

use super::icon::{Icon, IconName};
use crate::animation::{duration, lerp_color, transition};
use crate::interaction::focusable;
use crate::ripple::ripple;
use crate::theme::{ActiveTheme, shape, state};

type ChangeHandler = Box<dyn Fn(&bool, &mut Window, &mut App) + 'static>;

/// Material 3 checkbox (18px box inside a 40px circular touch target). Controlled.
#[derive(IntoElement)]
pub struct Checkbox {
    id: ElementId,
    checked: bool,
    disabled: bool,
    on_change: Option<ChangeHandler>,
}

impl Checkbox {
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

impl RenderOnce for Checkbox {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = cx.theme().colors.clone();
        let (on, dis) = (self.checked, self.disabled);
        let accent = if dis {
            c.on_surface.opacity(state::DISABLED_CONTENT)
        } else {
            c.primary
        };
        let next = !on;

        // 0.0 = unchecked, 1.0 = checked: the box fills, its border takes the accent color
        // and the check mark fades in.
        let p = transition(
            (self.id.clone(), "anim"),
            if on { 1.0 } else { 0.0 },
            duration::SHORT,
            window,
            cx,
        );
        let off_border = if dis {
            c.on_surface.opacity(state::DISABLED_CONTENT)
        } else {
            c.on_surface_variant
        };
        let border = lerp_color(off_border, accent, p);
        let fill = lerp_color(gpui::transparent_black(), accent, p);
        let check_fg = if dis { c.surface } else { c.on_primary };

        let id = self.id.clone();
        let base = div().id(self.id);
        let base = if dis {
            base
        } else {
            ripple(base, &id, accent.opacity(0.12), shape::FULL, window, cx)
        };
        let mut el = base
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(40.0))
            .rounded(shape::FULL)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(18.0))
                    .rounded(px(2.0))
                    .border_2()
                    .border_color(border)
                    .bg(fill)
                    .child(
                        div()
                            .flex_none()
                            .size(px(16.0))
                            .opacity(p)
                            .child(Icon::new(IconName::Check).size(px(16.0)).color(check_fg)),
                    ),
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
