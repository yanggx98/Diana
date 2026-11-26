use std::rc::Rc;

use gpui::{
    AnyElement, App, IntoElement, MouseButton, ParentElement, RenderOnce, SharedString, Window,
    deferred, div, prelude::*, px,
};
use smallvec::SmallVec;

use crate::animation::{duration, transition_from};
use crate::interaction::{overlay_focus, overlay_scope};
use crate::theme::{ActiveTheme, TypographyExt, elevation, shape, type_scale};

type DismissHandler = Rc<dyn Fn(&mut Window, &mut App) + 'static>;

/// Material 3 basic dialog.
///
/// Place it as the *last* child of a **non-scrolling** `relative()` element that fills the
/// window (inside a scrolling container the scrim would scroll away with the content).
///
/// Two ways to show it:
/// - render it only while visible: it animates in, but disappears instantly on close;
/// - always render it and drive it with [`Dialog::open`]: it animates both in and out.
///
/// While open, focus moves into the dialog, `Tab` stays inside it and `Esc` / a scrim click
/// call `on_dismiss`.
///
/// ```ignore
/// Dialog::new("Discard draft?")
///     .open(self.dialog_open)
///     .child("This cannot be undone.")
///     .action(Button::new("cancel", "Cancel").text())
///     .action(Button::new("ok", "Discard").text())
///     .on_dismiss(|_, _| { ... })
/// ```
#[derive(IntoElement)]
pub struct Dialog {
    title: SharedString,
    children: SmallVec<[AnyElement; 2]>,
    actions: SmallVec<[AnyElement; 2]>,
    on_dismiss: Option<DismissHandler>,
    open: bool,
}

impl Dialog {
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self {
            title: title.into(),
            children: SmallVec::new(),
            actions: SmallVec::new(),
            on_dismiss: None,
            open: true,
        }
    }

    /// Add a bottom-row action (usually a text `Button`).
    pub fn action(mut self, action: impl IntoElement) -> Self {
        self.actions.push(action.into_any_element());
        self
    }

    /// Called when the scrim is clicked or `Esc` is pressed.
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

impl ParentElement for Dialog {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements)
    }
}

impl RenderOnce for Dialog {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = cx.theme().colors.clone();
        // Scrim fades while the card fades and rises into place; reversed on close.
        let p = transition_from(
            "dialog-anim",
            0.0,
            if self.open { 1.0 } else { 0.0 },
            duration::MEDIUM,
            window,
            cx,
        );
        if !self.open && p < 0.005 {
            return div().into_any_element();
        }
        let focus = overlay_focus("dialog-focus", self.open, window, cx);

        let on_dismiss = self.on_dismiss;
        let click_dismiss = on_dismiss.clone();
        let esc_dismiss = on_dismiss;

        let scrim = div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(c.scrim.opacity(0.32 * p))
            .occlude()
            .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                if let Some(f) = &click_dismiss {
                    f(w, cx);
                }
            });

        deferred(
            overlay_scope(scrim, &focus, true, esc_dismiss).child(
                div()
                    .relative()
                    .top(px((1.0 - p) * 24.0))
                    .opacity(p)
                    .flex()
                    .flex_col()
                    .gap(px(16.0))
                    .min_w(px(280.0))
                    .max_w(px(560.0))
                    .p(px(24.0))
                    .rounded(shape::EXTRA_LARGE)
                    .bg(c.surface_container_high)
                    .shadow(elevation(3, c.shadow))
                    .text_color(c.on_surface_variant)
                    .type_style(type_scale::BODY_MEDIUM)
                    // swallow clicks so they don't reach the scrim
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .text_color(c.on_surface)
                            .type_style(type_scale::HEADLINE_SMALL)
                            .child(self.title),
                    )
                    .children(self.children)
                    .when(!self.actions.is_empty(), |d| {
                        d.child(
                            div()
                                .flex()
                                .justify_end()
                                .gap(px(8.0))
                                .pt(px(8.0))
                                .children(self.actions),
                        )
                    }),
            ),
        )
        .with_priority(10)
        .into_any_element()
    }
}
