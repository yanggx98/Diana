use gpui::{
    AnyElement, App, IntoElement, ParentElement, Pixels, RenderOnce, Window, div, prelude::*, px,
};
use smallvec::SmallVec;

use crate::theme::{ActiveTheme, shape};

/// Height of the toolbar container, in px.
pub const FLOATING_TOOLBAR_HEIGHT: f32 = 64.0;
/// Space between the items.
const ITEM_GAP: f32 = 8.0;
/// Space between the container edge and the first and last item.
const EDGE_PADDING: f32 = 16.0;

/// Material 3 Expressive floating toolbar, standard color scheme: a pill-shaped
/// `surface_container` row, 64dp high, holding icon buttons, buttons or text fields (add them
/// with `.child(..)`).
///
/// The toolbar is only the container. Place it yourself (for instance absolutely positioned at
/// the bottom of a content area, with the margin you want), and choose the items' variants: the
/// spec uses filled, toggle tonal and standard icon buttons.
///
/// Not done: the vibrant color scheme, the vertical layout and the FAB pairing.
#[derive(IntoElement)]
pub struct FloatingToolbar {
    corner: Pixels,
    height: f32,
    children: SmallVec<[AnyElement; 8]>,
}

impl FloatingToolbar {
    pub fn new() -> Self {
        Self {
            corner: shape::FULL,
            height: FLOATING_TOOLBAR_HEIGHT,
            children: SmallVec::new(),
        }
    }

    /// Height of the container in px, 64 by default (the spec size). Pair a smaller one with
    /// smaller items, e.g. `ButtonSize::ExtraSmall` icon buttons for 48.
    pub fn height(mut self, height: f32) -> Self {
        self.height = height;
        self
    }

    /// Corner radius of the container, `shape::FULL` (a pill) by default.
    pub fn corner(mut self, corner: Pixels) -> Self {
        self.corner = corner;
        self
    }
}

impl Default for FloatingToolbar {
    fn default() -> Self {
        Self::new()
    }
}

impl ParentElement for FloatingToolbar {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for FloatingToolbar {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = cx.theme().colors.clone();
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(ITEM_GAP))
            .h(px(self.height))
            .px(px(EDGE_PADDING))
            .rounded(self.corner)
            .bg(c.surface_container)
            .children(self.children)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measurements_follow_the_spec() {
        // 64dp high, 8dp between items, at least 16dp outside padding
        assert_eq!(FLOATING_TOOLBAR_HEIGHT, 64.0);
        assert_eq!(ITEM_GAP, 8.0);
        assert_eq!(EDGE_PADDING, 16.0);
    }

    #[test]
    fn a_small_icon_button_fits_with_room_above_and_below() {
        use crate::components::ButtonSize;
        assert!(ButtonSize::Small.height() < FLOATING_TOOLBAR_HEIGHT);
    }

    #[test]
    fn the_container_is_a_pill_unless_told_otherwise() {
        assert_eq!(FloatingToolbar::new().corner, shape::FULL);
        assert_eq!(
            FloatingToolbar::new().corner(shape::SMALL).corner,
            shape::SMALL
        );
    }
}
