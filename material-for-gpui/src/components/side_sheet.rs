use std::rc::Rc;

use gpui::{
    AnyElement, App, IntoElement, MouseButton, ParentElement, RenderOnce, SharedString, Window,
    deferred, div, prelude::*, px,
};
use smallvec::SmallVec;

use super::icon::IconName;
use super::icon_button::IconButton;
use crate::animation::{duration, transition_from};
use crate::interaction::{overlay_focus, overlay_scope};
use crate::theme::{ActiveTheme, TypographyExt, elevation, shape, type_scale};

type DismissHandler = Rc<dyn Fn(&mut Window, &mut App) + 'static>;

const WIDTH: f32 = 400.0;

/// Material 3 side sheet: a panel docked to the right edge with a title, a close button,
/// content and optional bottom actions.
///
/// - `modal(true)` (default): scrim + slide-in from the right. Place it in a **non-scrolling**
///   `relative()` ancestor that fills the window. Render it only while open (enter animation
///   only), or always render it and drive it with [`SideSheet::open`] (enter and exit). While
///   open, focus moves into the sheet, `Tab` stays inside it, and the close button, a scrim
///   click or `Esc` call `on_dismiss`.
/// - `modal(false)`: just the 400px panel, to lay out inline next to your content.
#[derive(IntoElement)]
pub struct SideSheet {
    title: SharedString,
    children: SmallVec<[AnyElement; 4]>,
    actions: SmallVec<[AnyElement; 2]>,
    modal: bool,
    open: bool,
    on_dismiss: Option<DismissHandler>,
}

impl SideSheet {
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self {
            title: title.into(),
            children: SmallVec::new(),
            actions: SmallVec::new(),
            modal: true,
            open: true,
            on_dismiss: None,
        }
    }
    /// Add a bottom-row action (usually a `Button`).
    pub fn action(mut self, el: impl IntoElement) -> Self {
        self.actions.push(el.into_any_element());
        self
    }
    pub fn modal(mut self, modal: bool) -> Self {
        self.modal = modal;
        self
    }
    /// Show or hide the modal sheet with animation (default `true`).
    pub fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }
    pub fn on_dismiss(mut self, f: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_dismiss = Some(Rc::new(f));
        self
    }
}

impl ParentElement for SideSheet {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements)
    }
}

impl RenderOnce for SideSheet {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = cx.theme().colors.clone();
        let close = self.on_dismiss.clone();

        let panel = div()
            .flex()
            .flex_col()
            .gap(px(16.0))
            .w(px(WIDTH))
            .h_full()
            .flex_none()
            .p(px(24.0))
            .bg(c.surface_container_low)
            .when(self.modal, |d| {
                d.rounded_l(shape::LARGE).shadow(elevation(1, c.shadow))
            })
            .text_color(c.on_surface_variant)
            .type_style(type_scale::BODY_MEDIUM)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_color(c.on_surface)
                            .type_style(type_scale::TITLE_LARGE)
                            .child(self.title),
                    )
                    .child(
                        IconButton::new("side-sheet-close", IconName::Close)
                            .tooltip("Close")
                            .on_click(move |_, w, cx| {
                                if let Some(f) = &close {
                                    f(w, cx);
                                }
                            }),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap(px(12.0))
                    .children(self.children),
            )
            .when(!self.actions.is_empty(), |d| {
                d.child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(px(8.0))
                        .children(self.actions),
                )
            });

        if !self.modal {
            return panel.into_any_element();
        }

        // The scrim fades while the panel slides in from the right; reversed on close.
        let p = transition_from(
            "side-sheet-anim",
            0.0,
            if self.open { 1.0 } else { 0.0 },
            duration::LONG,
            window,
            cx,
        );
        if !self.open && p < 0.005 {
            return div().into_any_element();
        }
        let focus = overlay_focus("side-sheet-focus", self.open, window, cx);
        let panel = panel.relative().left(px((1.0 - p) * WIDTH));

        let on_dismiss = self.on_dismiss;
        let click_dismiss = on_dismiss.clone();
        let scrim = div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .justify_end()
            .bg(c.scrim.opacity(0.32 * p))
            .occlude()
            .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                if let Some(f) = &click_dismiss {
                    f(w, cx);
                }
            });
        deferred(
            overlay_scope(scrim, &focus, true, on_dismiss)
                .child(panel.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())),
        )
        .with_priority(10)
        .into_any_element()
    }
}
