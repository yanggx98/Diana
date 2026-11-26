use std::rc::Rc;

use gpui::{App, ClickEvent, IntoElement, RenderOnce, SharedString, Window, div, prelude::*, px};

use super::button::Button;
use super::icon::{Icon, IconName};
use crate::theme::{ActiveTheme, TypographyExt, shape, type_scale};

type ActionHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

/// Material 3 banner: a persistent message with up to two text actions, full width.
///
/// ```ignore
/// Banner::new("banner", "Your storage is almost full.")
///     .icon(IconName::Info)
///     .action("Dismiss", |_, _, _| { ... })
///     .action("Manage", |_, _, _| { ... })
/// ```
#[derive(IntoElement)]
pub struct Banner {
    id: SharedString,
    message: SharedString,
    icon: Option<IconName>,
    actions: Vec<(SharedString, ActionHandler)>,
}

impl Banner {
    pub fn new(id: impl Into<SharedString>, message: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            message: message.into(),
            icon: None,
            actions: Vec::new(),
        }
    }
    pub fn icon(mut self, icon: IconName) -> Self {
        self.icon = Some(icon);
        self
    }
    pub fn action(
        mut self,
        label: impl Into<SharedString>,
        f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.actions.push((label.into(), Rc::new(f)));
        self
    }
}

impl RenderOnce for Banner {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = cx.theme().colors.clone();
        let id = self.id;

        let actions = self
            .actions
            .into_iter()
            .enumerate()
            .map(|(i, (label, handler))| {
                Button::new((id.clone(), i), label)
                    .text()
                    .on_click(move |e, w, cx| handler(e, w, cx))
            });

        div()
            .flex()
            .items_start()
            .gap(px(16.0))
            .w_full()
            .px(px(16.0))
            .pt(px(24.0))
            .pb(px(8.0))
            .bg(c.surface_container_low)
            .border_b_1()
            .border_color(c.outline_variant)
            .when_some(self.icon, |d, icon| {
                d.child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .size(px(40.0))
                        .rounded(shape::FULL)
                        .bg(c.primary_container)
                        .child(Icon::new(icon).size(px(24.0)).color(c.on_primary_container)),
                )
            })
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap(px(16.0))
                    .child(
                        div()
                            .text_color(c.on_surface_variant)
                            .type_style(type_scale::BODY_MEDIUM)
                            .child(self.message),
                    )
                    .child(div().flex().justify_end().gap(px(8.0)).children(actions)),
            )
    }
}
