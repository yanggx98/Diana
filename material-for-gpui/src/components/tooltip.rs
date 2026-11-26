use gpui::{AnyView, App, Context, IntoElement, Render, SharedString, Window, div, prelude::*, px};

use crate::theme::{ActiveTheme, TypographyExt, shape, type_scale};

/// Material 3 plain tooltip. Use with any stateful element's `.tooltip(..)`:
/// `div().id("x").tooltip(Tooltip::text("Add to favorites"))`.
/// `Button`, `IconButton` and `Fab` also expose `.tooltip("...")` directly.
pub struct Tooltip {
    text: SharedString,
}

impl Tooltip {
    pub fn text(
        text: impl Into<SharedString>,
    ) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
        let text = text.into();
        move |_, cx| cx.new(|_| Tooltip { text: text.clone() }).into()
    }
}

impl Render for Tooltip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = cx.theme().colors.clone();
        div()
            // keep the tooltip off the cursor
            .mt(px(8.0))
            .px(px(8.0))
            .py(px(4.0))
            .rounded(shape::EXTRA_SMALL)
            .bg(c.inverse_surface)
            .text_color(c.inverse_on_surface)
            .type_style(type_scale::BODY_SMALL)
            .child(self.text.clone())
    }
}
