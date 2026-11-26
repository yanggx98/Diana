use gpui::{
    App, ClickEvent, ElementId, IntoElement, RenderOnce, SharedString, Window, deferred, div,
    prelude::*, px,
};

use super::icon::{Icon, IconName};
use crate::animation::{duration, transition_from};
use crate::theme::{ActiveTheme, TypographyExt, shape, state, state_layer, type_scale};

type ActionHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;
type DismissHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

/// Material 3 snackbar, floating at the bottom center of the nearest `relative()` ancestor
/// (usually your root). Render it only while visible; hide it yourself (e.g. after a timer).
#[derive(IntoElement)]
pub struct Snackbar {
    message: SharedString,
    action: Option<(SharedString, ActionHandler)>,
    on_dismiss: Option<DismissHandler>,
    bottom: f32,
    open: bool,
}

impl Snackbar {
    pub fn new(message: impl Into<SharedString>) -> Self {
        Self {
            message: message.into(),
            action: None,
            on_dismiss: None,
            bottom: 16.0,
            open: true,
        }
    }
    /// Show or hide with animation (default `true`). Always render the snackbar and drive it
    /// with this for an exit animation; rendering it only while visible gives enter only.
    pub fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }
    pub fn action(
        mut self,
        label: impl Into<SharedString>,
        f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.action = Some((label.into(), Box::new(f)));
        self
    }
    /// Shows a close icon; called when it is clicked.
    pub fn on_dismiss(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_dismiss = Some(Box::new(f));
        self
    }
    /// Distance from the bottom edge (default 16px).
    pub fn bottom(mut self, px: f32) -> Self {
        self.bottom = px;
        self
    }
}

impl RenderOnce for Snackbar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = cx.theme().colors.clone();
        // Fade while rising 16px into place; reversed on close.
        let p = transition_from(
            "snackbar-anim",
            0.0,
            if self.open { 1.0 } else { 0.0 },
            duration::MEDIUM,
            window,
            cx,
        );
        if !self.open && p < 0.005 {
            return div().into_any_element();
        }
        let fg = c.inverse_on_surface;
        let action_color = c.inverse_primary;

        let bar = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .min_h(px(48.0))
            .min_w(px(344.0))
            .max_w(px(560.0))
            .pl(px(16.0))
            .pr(px(8.0))
            .py(px(6.0))
            .rounded(shape::EXTRA_SMALL)
            .bg(c.inverse_surface)
            .text_color(fg)
            .shadow(crate::theme::elevation(3, c.shadow))
            .child(
                div()
                    .flex_1()
                    .type_style(type_scale::BODY_MEDIUM)
                    .child(self.message),
            )
            .when_some(self.action, |d, (label, handler)| {
                let hover = state_layer(gpui::transparent_black(), action_color, state::HOVER);
                d.child(
                    div()
                        .id(ElementId::Name("snackbar-action".into()))
                        .flex()
                        .items_center()
                        .h(px(36.0))
                        .px(px(12.0))
                        .rounded(shape::FULL)
                        .text_color(action_color)
                        .type_style(type_scale::LABEL_LARGE)
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover))
                        .on_click(move |e, w, cx| handler(e, w, cx))
                        .child(label),
                )
            })
            .when_some(self.on_dismiss, |d, handler| {
                let hover = state_layer(gpui::transparent_black(), fg, state::HOVER);
                d.child(
                    div()
                        .id(ElementId::Name("snackbar-close".into()))
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(36.0))
                        .rounded(shape::FULL)
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover))
                        .on_click(move |e, w, cx| handler(e, w, cx))
                        .child(Icon::new(IconName::Close).size(px(20.0)).color(fg)),
                )
            });

        deferred(
            div()
                .absolute()
                .left_0()
                .bottom(px(self.bottom - (1.0 - p) * 16.0))
                .opacity(p)
                .w_full()
                .flex()
                .justify_center()
                .child(bar),
        )
        .with_priority(20)
        .into_any_element()
    }
}
