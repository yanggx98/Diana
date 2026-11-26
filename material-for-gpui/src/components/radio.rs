use gpui::{App, CursorStyle, ElementId, IntoElement, RenderOnce, Window, div, prelude::*, px};

use crate::animation::{duration, lerp_color, transition};
use crate::interaction::focusable;
use crate::ripple::ripple;
use crate::theme::{ActiveTheme, shape, state};

type ClickHandler = Box<dyn Fn(&mut Window, &mut App) + 'static>;

/// Material 3 radio button. Controlled: the parent decides which one is `selected`.
#[derive(IntoElement)]
pub struct Radio {
    id: ElementId,
    selected: bool,
    disabled: bool,
    on_select: Option<ClickHandler>,
}

impl Radio {
    pub fn new(id: impl Into<ElementId>, selected: bool) -> Self {
        Self {
            id: id.into(),
            selected,
            disabled: false,
            on_select: None,
        }
    }
    pub fn disabled(mut self, d: bool) -> Self {
        self.disabled = d;
        self
    }
    pub fn on_select(mut self, f: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Box::new(f));
        self
    }
}

impl RenderOnce for Radio {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = cx.theme().colors.clone();
        let (sel, dis) = (self.selected, self.disabled);
        let on_color = if dis {
            c.on_surface.opacity(state::DISABLED_CONTENT)
        } else {
            c.primary
        };
        let off_color = if dis {
            c.on_surface.opacity(state::DISABLED_CONTENT)
        } else {
            c.on_surface_variant
        };
        // 0.0 = unselected, 1.0 = selected: the ring recolors and the dot grows from nothing
        let p = transition(
            (self.id.clone(), "anim"),
            if sel { 1.0 } else { 0.0 },
            duration::SHORT,
            window,
            cx,
        );
        let ring = lerp_color(off_color, on_color, p);

        let id = self.id.clone();
        let base = div().id(self.id);
        let base = if dis {
            base
        } else {
            ripple(base, &id, ring.opacity(0.12), shape::FULL, window, cx)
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
                    .size(px(20.0))
                    .rounded(shape::FULL)
                    .border_2()
                    .border_color(ring)
                    .child(
                        div()
                            .size(px(10.0 * p))
                            .flex_none()
                            .rounded(shape::FULL)
                            .bg(ring),
                    ),
            );
        if dis {
            el = el.cursor(CursorStyle::OperationNotAllowed);
        } else {
            el = focusable(el.cursor_pointer(), vec![], cx);
            if let Some(h) = self.on_select {
                el = el.on_click(move |_, w, cx| h(w, cx));
            }
        }
        el
    }
}
