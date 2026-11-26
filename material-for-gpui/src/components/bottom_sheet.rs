use std::rc::Rc;

use gpui::{
    AnyElement, App, IntoElement, MouseButton, ParentElement, RenderOnce, Window, deferred, div,
    prelude::*, px,
};
use smallvec::SmallVec;

use crate::animation::{duration, transition_from};
use crate::interaction::{overlay_focus, overlay_scope};
use crate::theme::{ActiveTheme, elevation, shape};

type DismissHandler = Rc<dyn Fn(&mut Window, &mut App) + 'static>;

/// Material 3 modal bottom sheet: scrim + a sheet anchored to the bottom, with a drag handle.
///
/// Place it in a **non-scrolling** `relative()` ancestor that fills the window. Render it only
/// while open (enter animation only), or always render it and drive it with
/// [`BottomSheet::open`] (enter and exit animation). While open, focus moves into the sheet,
/// `Tab` stays inside it, and a scrim click or `Esc` calls `on_dismiss`.
#[derive(IntoElement)]
pub struct BottomSheet {
    children: SmallVec<[AnyElement; 4]>,
    on_dismiss: Option<DismissHandler>,
    open: bool,
}

impl BottomSheet {
    pub fn new() -> Self {
        Self {
            children: SmallVec::new(),
            on_dismiss: None,
            open: true,
        }
    }
    pub fn on_dismiss(mut self, f: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_dismiss = Some(Rc::new(f));
        self
    }
    /// Show or hide with animation (default `true`).
    pub fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }
}

impl Default for BottomSheet {
    fn default() -> Self {
        Self::new()
    }
}

impl ParentElement for BottomSheet {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements)
    }
}

impl RenderOnce for BottomSheet {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = cx.theme().colors.clone();
        // The scrim fades while the sheet rises and fades; reversed on close.
        let p = transition_from(
            "bottom-sheet-anim",
            0.0,
            if self.open { 1.0 } else { 0.0 },
            duration::LONG,
            window,
            cx,
        );
        if !self.open && p < 0.005 {
            return div().into_any_element();
        }
        let focus = overlay_focus("bottom-sheet-focus", self.open, window, cx);

        let on_dismiss = self.on_dismiss;
        let click_dismiss = on_dismiss.clone();

        let scrim = div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .flex_col()
            .justify_end()
            .items_center()
            .bg(c.scrim.opacity(0.32 * p))
            .occlude()
            .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                if let Some(f) = &click_dismiss {
                    f(w, cx);
                }
            });

        deferred(
            overlay_scope(scrim, &focus, true, on_dismiss).child(
                div()
                    .relative()
                    .top(px((1.0 - p) * 96.0))
                    .opacity(p)
                    .flex()
                    .flex_col()
                    .w_full()
                    .max_w(px(640.0))
                    .px(px(16.0))
                    .pb(px(24.0))
                    .rounded_t(shape::EXTRA_LARGE)
                    .bg(c.surface_container_low)
                    .text_color(c.on_surface)
                    .shadow(elevation(1, c.shadow))
                    // clicks on the sheet must not reach the scrim
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        div().flex().justify_center().py(px(16.0)).child(
                            div()
                                .w(px(32.0))
                                .h(px(4.0))
                                .rounded(shape::FULL)
                                .bg(c.on_surface_variant.opacity(0.4)),
                        ),
                    )
                    .children(self.children),
            ),
        )
        .with_priority(10)
        .into_any_element()
    }
}
