use std::rc::Rc;

use gpui::{
    AnyElement, App, IntoElement, MouseButton, RenderOnce, SharedString, Window, deferred, div,
    prelude::*, px, transparent_black,
};

use super::icon::{Icon, IconName};
use crate::animation::{duration, transition_from};
use crate::interaction::{focusable, overlay_focus, overlay_scope};
use crate::ripple::ripple;
use crate::theme::{ActiveTheme, TypographyExt, shape, type_scale};

type SelectHandler = Rc<dyn Fn(&usize, &mut Window, &mut App) + 'static>;
type DismissHandler = Rc<dyn Fn(&mut Window, &mut App) + 'static>;

/// One destination of a [`NavigationDrawer`].
pub struct DrawerItem {
    icon: IconName,
    label: SharedString,
    trailing: Option<SharedString>,
}

impl DrawerItem {
    pub fn new(icon: IconName, label: impl Into<SharedString>) -> Self {
        Self {
            icon,
            label: label.into(),
            trailing: None,
        }
    }
    /// Badge-like trailing text such as an unread count.
    pub fn trailing(mut self, t: impl Into<SharedString>) -> Self {
        self.trailing = Some(t.into());
        self
    }
}

/// Material 3 navigation drawer. `modal(true)` (default) draws a scrim and slides over the window
/// like a side sheet; `modal(false)` renders just the standard 360px panel inline.
///
/// For the modal form, place it as a child of a **non-scrolling** `relative()` ancestor that fills
/// the window. Render it only while open (enter animation only), or always render it and drive it
/// with [`NavigationDrawer::open`] (enter and exit animation). While open, focus moves into the
/// drawer, `Tab` stays inside it, and a scrim click or `Esc` calls `on_dismiss`.
#[derive(IntoElement)]
pub struct NavigationDrawer {
    id: SharedString,
    headline: Option<SharedString>,
    items: Vec<DrawerItem>,
    selected: usize,
    modal: bool,
    open: bool,
    on_select: Option<SelectHandler>,
    on_dismiss: Option<DismissHandler>,
}

impl NavigationDrawer {
    pub fn new(id: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            headline: None,
            items: Vec::new(),
            selected: 0,
            modal: true,
            open: true,
            on_select: None,
            on_dismiss: None,
        }
    }
    /// Show or hide the modal drawer with animation (default `true`).
    pub fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }
    pub fn headline(mut self, h: impl Into<SharedString>) -> Self {
        self.headline = Some(h.into());
        self
    }
    pub fn item(mut self, item: DrawerItem) -> Self {
        self.items.push(item);
        self
    }
    pub fn selected(mut self, i: usize) -> Self {
        self.selected = i;
        self
    }
    pub fn modal(mut self, m: bool) -> Self {
        self.modal = m;
        self
    }
    pub fn on_select(mut self, f: impl Fn(&usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Rc::new(f));
        self
    }
    pub fn on_dismiss(mut self, f: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_dismiss = Some(Rc::new(f));
        self
    }
}

impl RenderOnce for NavigationDrawer {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = cx.theme().colors.clone();

        let rows: Vec<AnyElement> = self
            .items
            .into_iter()
            .enumerate()
            .map(|(i, item)| {
                let selected = i == self.selected;
                let (bg, fg) = if selected {
                    (c.secondary_container, c.on_secondary_container)
                } else {
                    (transparent_black(), c.on_surface_variant)
                };
                let handler = self.on_select.clone();
                let row_id: gpui::ElementId = (self.id.clone(), i).into();

                let el = ripple(
                    div().id(row_id.clone()),
                    &row_id,
                    fg.opacity(0.12),
                    shape::FULL,
                    window,
                    cx,
                )
                .flex()
                .items_center()
                .gap(px(12.0))
                .h(px(56.0))
                .px(px(16.0))
                .rounded(shape::FULL)
                .bg(bg)
                .text_color(fg)
                .type_style(type_scale::LABEL_LARGE)
                .cursor_pointer()
                .child(Icon::new(item.icon).size(px(24.0)).color(fg))
                .child(div().flex_1().child(item.label))
                .when_some(item.trailing, |d, t| d.child(div().child(t)))
                .when_some(handler, |d, h| d.on_click(move |_, w, cx| h(&i, w, cx)));
                focusable(el, vec![], cx).into_any_element()
            })
            .collect();

        let panel = div()
            .flex()
            .flex_col()
            .w(px(360.0))
            .h_full()
            .flex_none()
            .px(px(12.0))
            .py(px(12.0))
            .bg(c.surface_container_low)
            .when(self.modal, |d| d.rounded_r(shape::LARGE))
            .text_color(c.on_surface_variant)
            .when_some(self.headline, |d, h| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .h(px(56.0))
                        .px(px(16.0))
                        .type_style(type_scale::TITLE_SMALL)
                        .child(h),
                )
            })
            .children(rows);

        if !self.modal {
            return panel.into_any_element();
        }

        // The scrim fades while the panel slides in from the left edge; reversed on close.
        let p = transition_from(
            "drawer-anim",
            0.0,
            if self.open { 1.0 } else { 0.0 },
            duration::LONG,
            window,
            cx,
        );
        if !self.open && p < 0.005 {
            return div().into_any_element();
        }
        let focus = overlay_focus("drawer-focus", self.open, window, cx);
        let panel = panel.relative().left(px(-(1.0 - p) * 360.0));

        let on_dismiss = self.on_dismiss;
        let click_dismiss = on_dismiss.clone();
        let scrim = div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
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
