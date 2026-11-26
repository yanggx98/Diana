use std::rc::Rc;

use gpui::{
    AnyElement, App, IntoElement, ParentElement, RenderOnce, SharedString, Window, div, prelude::*,
    px,
};
use smallvec::SmallVec;

use super::icon::{Icon, IconName};
use crate::animation::{duration, lerp_color, transition};
use crate::interaction::focusable;
use crate::ripple::ripple;
use crate::theme::{ActiveTheme, Surface, TypographyExt, shape, type_scale};

type SelectHandler = Rc<dyn Fn(&usize, &mut Window, &mut App) + 'static>;

/// A destination shown in a [`NavigationBar`] or [`NavigationRail`].
pub struct NavItem {
    icon: IconName,
    label: SharedString,
}

impl NavItem {
    pub fn new(icon: IconName, label: impl Into<SharedString>) -> Self {
        Self {
            icon,
            label: label.into(),
        }
    }
}

/// Shared rendering of one destination: an icon in a pill + a label.
fn destination(
    id: (SharedString, usize),
    item: NavItem,
    selected: bool,
    pill_width: f32,
    on_select: Option<SelectHandler>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let c = cx.theme().colors.clone();
    let i = id.1;

    // 0.0 = unselected, 1.0 = selected: the active indicator grows from the center and the
    // icon / label recolor.
    let p = transition(
        (gpui::ElementId::from(id.clone()), "anim"),
        if selected { 1.0 } else { 0.0 },
        duration::MEDIUM,
        window,
        cx,
    );
    let label_fg = lerp_color(c.on_surface_variant, c.on_surface, p);
    let icon_fg = lerp_color(c.on_surface_variant, c.on_secondary_container, p);

    let pill_id: gpui::ElementId = ("nav-pill", i).into();
    let pill = ripple(
        div().id(pill_id.clone()),
        &pill_id,
        icon_fg.opacity(0.12),
        shape::FULL,
        window,
        cx,
    )
    .flex()
    .items_center()
    .justify_center()
    .size_full()
    .rounded(shape::FULL)
    .child(Icon::new(item.icon).size(px(24.0)).color(icon_fg));

    // The indicator sits *beneath* the ripple pill so the ripple stays visible on top of it.
    let indicator_w = pill_width * p;
    let slot = div()
        .relative()
        .w(px(pill_width))
        .h(px(32.0))
        .child(
            div()
                .absolute()
                .top_0()
                .left(px((pill_width - indicator_w) / 2.0))
                .w(px(indicator_w))
                .h_full()
                .rounded(shape::FULL)
                .bg(c.secondary_container),
        )
        .child(pill);

    focusable(div().id(id), vec![], cx)
        .flex()
        .flex_col()
        .items_center()
        .gap(px(4.0))
        .py(px(4.0))
        .cursor_pointer()
        .child(slot)
        .child(
            div()
                .text_color(label_fg)
                .type_style(type_scale::LABEL_MEDIUM)
                .when(selected, |d| d.font_weight(gpui::FontWeight::BOLD))
                .child(item.label),
        )
        .when_some(on_select, |d, h| d.on_click(move |_, w, cx| h(&i, w, cx)))
        .into_any_element()
}

/// Material 3 bottom navigation bar (3–5 destinations). Controlled.
#[derive(IntoElement)]
pub struct NavigationBar {
    id: SharedString,
    items: Vec<NavItem>,
    selected: usize,
    on_select: Option<SelectHandler>,
}

impl NavigationBar {
    pub fn new(id: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            items: Vec::new(),
            selected: 0,
            on_select: None,
        }
    }
    pub fn item(mut self, item: NavItem) -> Self {
        self.items.push(item);
        self
    }
    pub fn selected(mut self, i: usize) -> Self {
        self.selected = i;
        self
    }
    pub fn on_select(mut self, f: impl Fn(&usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Rc::new(f));
        self
    }
}

impl RenderOnce for NavigationBar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = cx.theme().colors.clone();
        let cells: Vec<AnyElement> = self
            .items
            .into_iter()
            .enumerate()
            .map(|(i, item)| {
                div()
                    .flex_1()
                    .flex()
                    .justify_center()
                    .child(destination(
                        (self.id.clone(), i),
                        item,
                        i == self.selected,
                        64.0,
                        self.on_select.clone(),
                        window,
                        cx,
                    ))
                    .into_any_element()
            })
            .collect();

        div()
            .flex()
            .items_center()
            .w_full()
            .h(px(80.0))
            .px(px(8.0))
            .bg(c.surface_container)
            .children(cells)
    }
}

/// Material 3 navigation rail. Optional `.header(..)` slot above the destinations (FAB, menu).
#[derive(IntoElement)]
pub struct NavigationRail {
    id: SharedString,
    items: Vec<NavItem>,
    selected: usize,
    header: SmallVec<[AnyElement; 1]>,
    footer: SmallVec<[AnyElement; 1]>,
    surface: Surface,
    top_inset: f32,
    on_select: Option<SelectHandler>,
}

impl NavigationRail {
    pub fn new(id: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            items: Vec::new(),
            selected: 0,
            header: SmallVec::new(),
            footer: SmallVec::new(),
            surface: Surface::Surface,
            top_inset: 44.0,
            on_select: None,
        }
    }
    /// Element pinned to the bottom of the rail (settings, avatar).
    pub fn footer(mut self, el: impl IntoElement) -> Self {
        self.footer.push(el.into_any_element());
        self
    }
    /// The surface level behind the rail (default `Surface::Surface`). Use the level of what
    /// the rail sits on to make it blend in.
    pub fn surface(mut self, surface: Surface) -> Self {
        self.surface = surface;
        self
    }
    /// Space above the first element, in px (default 44, the M3 spec for a menu / FAB slot).
    pub fn top_inset(mut self, px: f32) -> Self {
        self.top_inset = px;
        self
    }
    pub fn item(mut self, item: NavItem) -> Self {
        self.items.push(item);
        self
    }
    pub fn selected(mut self, i: usize) -> Self {
        self.selected = i;
        self
    }
    pub fn header(mut self, el: impl IntoElement) -> Self {
        self.header.push(el.into_any_element());
        self
    }
    pub fn on_select(mut self, f: impl Fn(&usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Rc::new(f));
        self
    }
}

impl RenderOnce for NavigationRail {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = cx.theme().colors.clone();
        let cells: Vec<AnyElement> = self
            .items
            .into_iter()
            .enumerate()
            .map(|(i, item)| {
                destination(
                    (self.id.clone(), i),
                    item,
                    i == self.selected,
                    56.0,
                    self.on_select.clone(),
                    window,
                    cx,
                )
            })
            .collect();

        div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(12.0))
            .w(px(80.0))
            .h_full()
            .flex_none()
            .pt(px(self.top_inset))
            .pb(px(16.0))
            .bg(self.surface.color(&c))
            .children(self.header)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(12.0))
                    .children(cells),
            )
            .child(div().flex_1())
            .children(self.footer)
    }
}
