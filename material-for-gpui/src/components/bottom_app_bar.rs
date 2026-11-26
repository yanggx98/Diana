use gpui::{AnyElement, App, IntoElement, RenderOnce, Window, div, prelude::*, px};
use smallvec::SmallVec;

use crate::theme::ActiveTheme;

/// Material 3 bottom app bar: icon actions on the left, an optional FAB on the right.
///
/// ```ignore
/// BottomAppBar::new()
///     .action(IconButton::new("a1", IconName::Search))
///     .action(IconButton::new("a2", IconName::Edit))
///     .fab(Fab::new("fab", IconName::Add).size(FabSize::Regular))
/// ```
#[derive(IntoElement)]
pub struct BottomAppBar {
    actions: SmallVec<[AnyElement; 4]>,
    fab: Option<AnyElement>,
}

impl BottomAppBar {
    pub fn new() -> Self {
        Self {
            actions: SmallVec::new(),
            fab: None,
        }
    }
    pub fn action(mut self, el: impl IntoElement) -> Self {
        self.actions.push(el.into_any_element());
        self
    }
    pub fn fab(mut self, el: impl IntoElement) -> Self {
        self.fab = Some(el.into_any_element());
        self
    }
}

impl Default for BottomAppBar {
    fn default() -> Self {
        Self::new()
    }
}

impl RenderOnce for BottomAppBar {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = cx.theme().colors.clone();
        div()
            .flex()
            .items_center()
            .gap(px(4.0))
            .w_full()
            .h(px(80.0))
            .pl(px(16.0))
            .pr(px(16.0))
            .bg(c.surface_container)
            .text_color(c.on_surface_variant)
            .children(self.actions)
            .child(div().flex_1())
            .children(self.fab)
    }
}
