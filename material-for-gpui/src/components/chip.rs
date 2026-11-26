use gpui::{
    App, ClickEvent, ElementId, IntoElement, RenderOnce, SharedString, Window, div, prelude::*, px,
    transparent_black,
};

use super::icon::{Icon, IconName};
use crate::animation::{duration, lerp_color, transition};
use crate::interaction::focusable;
use crate::ripple::ripple;
use crate::theme::{ActiveTheme, TypographyExt, shape, state, state_layer, type_scale};

type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

/// Material 3 chip: assist, filter (`.selected(..)`), suggestion, or input (`.on_remove(..)`).
#[derive(IntoElement)]
pub struct Chip {
    id: ElementId,
    label: SharedString,
    selected: bool,
    icon: Option<IconName>,
    on_click: Option<ClickHandler>,
    on_remove: Option<ClickHandler>,
}

impl Chip {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            selected: false,
            icon: None,
            on_click: None,
            on_remove: None,
        }
    }
    pub fn selected(mut self, s: bool) -> Self {
        self.selected = s;
        self
    }
    pub fn icon(mut self, i: IconName) -> Self {
        self.icon = Some(i);
        self
    }
    pub fn on_click(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Box::new(f));
        self
    }
    /// Turns the chip into an input chip: shows a trailing "×" that calls `f`.
    pub fn on_remove(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_remove = Some(Box::new(f));
        self
    }
}

impl RenderOnce for Chip {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = cx.theme().colors.clone();
        // 0.0 = unselected, 1.0 = selected: container fills in, outline fades out
        let p = transition(
            (self.id.clone(), "anim"),
            if self.selected { 1.0 } else { 0.0 },
            duration::SHORT,
            window,
            cx,
        );
        let bg = lerp_color(transparent_black(), c.secondary_container, p);
        let fg = lerp_color(c.on_surface_variant, c.on_secondary_container, p);
        let outline = lerp_color(c.outline, transparent_black(), p);
        let lead = if self.selected {
            Some(IconName::Check)
        } else {
            self.icon
        };
        let removable = self.on_remove.is_some();

        // The chip body and the remove button are separate click targets, so tapping "×"
        // never also fires the chip's own `on_click`.
        // the body is square on the right edge when the remove button sits next to it
        let right = if removable { px(0.0) } else { shape::SMALL };
        let body_corners = gpui::Corners {
            top_left: shape::SMALL,
            bottom_left: shape::SMALL,
            top_right: right,
            bottom_right: right,
        };
        let mut body = ripple(
            div().id(self.id.clone()),
            &self.id,
            fg.opacity(0.12),
            body_corners,
            window,
            cx,
        )
        .flex()
        .items_center()
        .gap(px(8.0))
        .h_full()
        // round the body's own corners (overflow_hidden doesn't clip to rounded corners)
        .rounded_l(shape::SMALL)
        .when(!removable, |d| d.rounded_r(shape::SMALL))
        .pl(px(if lead.is_some() { 8.0 } else { 16.0 }))
        .pr(px(if removable { 8.0 } else { 16.0 }))
        .cursor_pointer()
        .when_some(lead, |d, i| d.child(Icon::new(i).size(px(18.0)).color(fg)))
        .child(self.label);
        body = focusable(body, vec![], cx);
        if let Some(h) = self.on_click {
            body = body.on_click(move |e, w, cx| h(e, w, cx));
        }

        div()
            .flex()
            .items_center()
            .h(px(32.0))
            .rounded(shape::SMALL)
            .bg(bg)
            .text_color(fg)
            .type_style(type_scale::LABEL_LARGE)
            .border_1()
            .border_color(outline)
            .child(body)
            .when_some(self.on_remove, |d, h| {
                let hover = state_layer(bg, fg, state::HOVER);
                d.child(
                    focusable(div().id((self.id.clone(), "remove")), vec![], cx)
                        .flex()
                        .items_center()
                        .justify_center()
                        .h_full()
                        .w(px(28.0))
                        .rounded_r(shape::SMALL)
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover))
                        .on_click(move |e, w, cx| h(e, w, cx))
                        .child(Icon::new(IconName::Close).size(px(18.0)).color(fg)),
                )
            })
    }
}
