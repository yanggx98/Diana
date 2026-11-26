use gpui::{
    AnyElement, App, ClickEvent, ElementId, IntoElement, RenderOnce, SharedString, Window, div,
    prelude::*, px,
};

use super::icon::{Icon, IconName};
use crate::interaction::focusable;
use crate::ripple::ripple;
use crate::theme::{ActiveTheme, TypographyExt, state, type_scale};

type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

enum Slot {
    Icon(IconName),
    Element(AnyElement),
}

/// Material 3 list item (one or two lines). Clickable when `on_click` is set.
#[derive(IntoElement)]
pub struct ListItem {
    id: ElementId,
    headline: SharedString,
    supporting: Option<SharedString>,
    leading: Option<Slot>,
    trailing_text: Option<SharedString>,
    trailing: Option<Slot>,
    selected: bool,
    disabled: bool,
    on_click: Option<ClickHandler>,
}

impl ListItem {
    pub fn new(id: impl Into<ElementId>, headline: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            headline: headline.into(),
            supporting: None,
            leading: None,
            trailing_text: None,
            trailing: None,
            selected: false,
            disabled: false,
            on_click: None,
        }
    }
    pub fn supporting(mut self, t: impl Into<SharedString>) -> Self {
        self.supporting = Some(t.into());
        self
    }
    pub fn leading_icon(mut self, icon: IconName) -> Self {
        self.leading = Some(Slot::Icon(icon));
        self
    }
    /// Any element (avatar, checkbox, ...) in the leading slot.
    pub fn leading(mut self, el: impl IntoElement) -> Self {
        self.leading = Some(Slot::Element(el.into_any_element()));
        self
    }
    pub fn trailing_text(mut self, t: impl Into<SharedString>) -> Self {
        self.trailing_text = Some(t.into());
        self
    }
    pub fn trailing_icon(mut self, icon: IconName) -> Self {
        self.trailing = Some(Slot::Icon(icon));
        self
    }
    pub fn trailing(mut self, el: impl IntoElement) -> Self {
        self.trailing = Some(Slot::Element(el.into_any_element()));
        self
    }
    pub fn selected(mut self, s: bool) -> Self {
        self.selected = s;
        self
    }
    pub fn disabled(mut self, d: bool) -> Self {
        self.disabled = d;
        self
    }
    pub fn on_click(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Box::new(f));
        self
    }
}

impl RenderOnce for ListItem {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = cx.theme().colors.clone();
        let two_line = self.supporting.is_some();
        let interactive = self.on_click.is_some() && !self.disabled;

        let dim = |col: gpui::Hsla| {
            if self.disabled {
                c.on_surface.opacity(state::DISABLED_CONTENT)
            } else {
                col
            }
        };
        let headline_fg = dim(c.on_surface);
        let supporting_fg = dim(c.on_surface_variant);
        let icon_fg = dim(c.on_surface_variant);

        let base = if self.selected {
            c.secondary_container
        } else {
            gpui::transparent_black()
        };

        let slot = |s: Slot| -> AnyElement {
            match s {
                Slot::Icon(i) => Icon::new(i)
                    .size(px(24.0))
                    .color(icon_fg)
                    .into_any_element(),
                Slot::Element(e) => e,
            }
        };

        let id = self.id.clone();
        let root = div().id(self.id);
        let root = if interactive {
            ripple(root, &id, c.on_surface.opacity(0.12), px(0.0), window, cx)
        } else {
            root
        };
        let mut el = root
            .flex()
            .items_center()
            .gap(px(16.0))
            .w_full()
            .min_h(px(if two_line { 72.0 } else { 56.0 }))
            .px(px(16.0))
            .py(px(8.0))
            .bg(base)
            .when_some(self.leading, |d, l| d.child(slot(l)))
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .text_color(headline_fg)
                            .type_style(type_scale::BODY_LARGE)
                            .child(self.headline),
                    )
                    .when_some(self.supporting, |d, s| {
                        d.child(
                            div()
                                .text_color(supporting_fg)
                                .type_style(type_scale::BODY_MEDIUM)
                                .child(s),
                        )
                    }),
            )
            .when_some(self.trailing_text, |d, t| {
                d.child(
                    div()
                        .text_color(supporting_fg)
                        .type_style(type_scale::LABEL_SMALL)
                        .child(t),
                )
            })
            .when_some(self.trailing, |d, t| d.child(slot(t)));

        if interactive {
            el = focusable(el.cursor_pointer(), vec![], cx);
            if let Some(h) = self.on_click {
                el = el.on_click(move |e, w, cx| h(e, w, cx));
            }
        }
        el
    }
}
