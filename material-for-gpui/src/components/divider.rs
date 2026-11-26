use gpui::{App, IntoElement, Pixels, RenderOnce, Window, div, prelude::*, px};

use crate::theme::ActiveTheme;

/// Divider (1px, `outline_variant`). Horizontal by default; use [`Divider::vertical`] inside a row.
#[derive(IntoElement)]
pub struct Divider {
    inset: Pixels,
    vertical: bool,
}

impl Divider {
    pub fn new() -> Self {
        Self {
            inset: px(0.0),
            vertical: false,
        }
    }
    /// A vertical divider that fills the height of its flex row.
    pub fn vertical() -> Self {
        Self {
            inset: px(0.0),
            vertical: true,
        }
    }
    /// Leading inset (left for horizontal, top for vertical), e.g. `px(16.)` for list dividers.
    pub fn inset(mut self, inset: Pixels) -> Self {
        self.inset = inset;
        self
    }
}

impl Default for Divider {
    fn default() -> Self {
        Self::new()
    }
}

impl RenderOnce for Divider {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let color = cx.theme().colors.outline_variant;
        if self.vertical {
            div()
                .h_full()
                .w(px(1.0))
                .flex_none()
                .pt(self.inset)
                .child(div().size_full().bg(color))
        } else {
            div()
                .w_full()
                .h(px(1.0))
                .flex_none()
                .pl(self.inset)
                .child(div().size_full().bg(color))
        }
    }
}
