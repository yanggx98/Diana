use gpui::{
    AnyElement, App, ElementId, IntoElement, ParentElement, Pixels, RenderOnce, ScrollHandle,
    SharedString, Window, div, point, prelude::*, px,
};
use smallvec::SmallVec;

use super::icon::IconName;
use super::icon_button::{IconButton, IconButtonVariant};
use crate::theme::{ActiveTheme, shape};

/// Material 3 carousel (uncontained, fixed item size): a horizontally scrolling strip of
/// rounded items. Scroll with the trackpad / `Shift` + wheel, or with the arrow buttons at the
/// left and right edges.
///
/// ```ignore
/// Carousel::new("carousel").item_size(px(200.), px(160.))
///     .item(div().child("One")).item(div().child("Two"))
/// ```
#[derive(IntoElement)]
pub struct Carousel {
    id: SharedString,
    items: SmallVec<[AnyElement; 6]>,
    item_width: Pixels,
    height: Pixels,
    gap: Pixels,
}

impl Carousel {
    pub fn new(id: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            items: SmallVec::new(),
            item_width: px(200.0),
            height: px(160.0),
            gap: px(8.0),
        }
    }
    pub fn item_size(mut self, width: Pixels, height: Pixels) -> Self {
        self.item_width = width;
        self.height = height;
        self
    }
    pub fn gap(mut self, gap: Pixels) -> Self {
        self.gap = gap;
        self
    }
    /// Adds an item; it is placed on a rounded container clipped to the item size.
    pub fn item(mut self, el: impl IntoElement) -> Self {
        self.items.push(el.into_any_element());
        self
    }
    /// Adds several items at once.
    pub fn items<E: IntoElement>(mut self, items: impl IntoIterator<Item = E>) -> Self {
        self.items
            .extend(items.into_iter().map(IntoElement::into_any_element));
        self
    }
}

impl ParentElement for Carousel {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.items.extend(elements)
    }
}

impl RenderOnce for Carousel {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = cx.theme().colors.clone();
        let base: ElementId = self.id.clone().into();
        let scroll = window
            .use_keyed_state((base.clone(), "scroll"), cx, |_, _| ScrollHandle::new())
            .read(cx)
            .clone();

        let step = self.item_width + self.gap;
        let offset = scroll.offset().x;
        let max = scroll.max_offset().width;
        let at_start = offset >= px(-0.5);
        let at_end = max <= px(0.5) || offset <= -max + px(0.5);

        let scroll_by = |handle: ScrollHandle, delta: Pixels| {
            move |_: &gpui::ClickEvent, window: &mut Window, _: &mut App| {
                let max = handle.max_offset().width;
                let target = (handle.offset().x + delta).max(-max).min(px(0.0));
                handle.set_offset(point(target, handle.offset().y));
                window.refresh();
            }
        };

        let nav =
            |side_left: bool, name: &'static str, icon: IconName, disabled: bool, handler: _| {
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .when(side_left, |d| d.left(px(8.0)))
                    .when(!side_left, |d| d.right(px(8.0)))
                    .flex()
                    .items_center()
                    .child(
                        IconButton::new((base.clone(), name), icon)
                            .variant(IconButtonVariant::Filled)
                            .disabled(disabled)
                            .on_click(handler),
                    )
            };

        let items = self.items.into_iter().map(|el| {
            div()
                .flex_none()
                .w(self.item_width)
                .h(self.height)
                .rounded(shape::EXTRA_LARGE)
                .bg(c.surface_container_highest)
                .text_color(c.on_surface)
                .overflow_hidden()
                .child(el)
        });

        div()
            .relative()
            .w_full()
            .child(
                div()
                    .id(self.id.clone())
                    .flex()
                    .gap(self.gap)
                    .w_full()
                    .overflow_x_scroll()
                    .track_scroll(&scroll)
                    .children(items),
            )
            .child(nav(
                true,
                "prev",
                IconName::ChevronLeft,
                at_start,
                scroll_by(scroll.clone(), step),
            ))
            .child(nav(
                false,
                "next",
                IconName::ChevronRight,
                at_end,
                scroll_by(scroll.clone(), -step),
            ))
    }
}
