use gpui::{App, IntoElement, RenderOnce, SharedString, Window, div, prelude::*, px};

use crate::theme::{ActiveTheme, TypographyExt, shape, type_scale};

/// Material 3 badge: a 6px dot, or a pill with a count (`999+` when above 999).
///
/// Position it yourself, e.g. inside a `relative()` icon wrapper:
/// `div().relative().child(icon).child(div().absolute().top(px(-4.)).right(px(-4.)).child(Badge::count(3)))`
#[derive(IntoElement)]
pub struct Badge {
    label: Option<SharedString>,
}

impl Badge {
    pub fn dot() -> Self {
        Self { label: None }
    }

    pub fn count(n: u32) -> Self {
        let label = if n > 999 {
            "999+".to_string()
        } else {
            n.to_string()
        };
        Self {
            label: Some(label.into()),
        }
    }

    pub fn text(label: impl Into<SharedString>) -> Self {
        Self {
            label: Some(label.into()),
        }
    }
}

impl RenderOnce for Badge {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = cx.theme().colors.clone();
        match self.label {
            None => div()
                .size(px(6.0))
                .flex_none()
                .rounded(shape::FULL)
                .bg(c.error),
            Some(l) => div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .min_w(px(16.0))
                .h(px(16.0))
                .px(px(4.0))
                .rounded(shape::FULL)
                .bg(c.error)
                .text_color(c.on_error)
                .type_style(type_scale::LABEL_SMALL)
                .child(l),
        }
    }
}
