use gpui::{
    AnyElement, App, Bounds, Entity, IntoElement, KeyDownEvent, Pixels, RenderOnce, SharedString,
    Window, canvas, div, prelude::*, px,
};

use super::icon::{Icon, IconName};
use crate::animation::{duration, lerp_color, transition};
use crate::interaction::{focusable, set_keyboard};
use crate::ripple::ripple;
use crate::theme::{ActiveTheme, TypographyExt, type_scale};

type SelectHandler = Box<dyn Fn(&usize, &mut Window, &mut App) + 'static>;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum TabsVariant {
    #[default]
    Primary,
    Secondary,
}

/// One tab: a label and an optional icon.
pub struct Tab {
    label: SharedString,
    icon: Option<IconName>,
}

impl Tab {
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            icon: None,
        }
    }
    pub fn icon(mut self, icon: IconName) -> Self {
        self.icon = Some(icon);
        self
    }
}

/// Material 3 fixed tabs (primary or secondary). Controlled: pass `selected`,
/// update it from `on_select`.
#[derive(IntoElement)]
pub struct Tabs {
    id: SharedString,
    tabs: Vec<Tab>,
    selected: usize,
    variant: TabsVariant,
    on_select: Option<SelectHandler>,
}

impl Tabs {
    pub fn new(id: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            tabs: Vec::new(),
            selected: 0,
            variant: TabsVariant::Primary,
            on_select: None,
        }
    }
    pub fn tab(mut self, tab: Tab) -> Self {
        self.tabs.push(tab);
        self
    }
    pub fn selected(mut self, i: usize) -> Self {
        self.selected = i;
        self
    }
    pub fn variant(mut self, v: TabsVariant) -> Self {
        self.variant = v;
        self
    }
    pub fn secondary(self) -> Self {
        self.variant(TabsVariant::Secondary)
    }
    pub fn on_select(mut self, f: impl Fn(&usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Box::new(f));
        self
    }
}

/// Measured geometry shared between the tabs and the sliding indicator.
#[derive(Default)]
struct TabsGeometry {
    row: Bounds<Pixels>,
    /// What the indicator spans for each tab: the tab's content (primary) or the whole tab
    /// (secondary).
    spans: Vec<Bounds<Pixels>>,
}

/// An invisible element that records its bounds into `geom` (`slot = None` for the row itself).
fn measure(geom: Entity<TabsGeometry>, slot: Option<usize>) -> impl IntoElement {
    canvas(
        move |bounds, window, cx| {
            let changed = geom.update(cx, |g, _| match slot {
                None => {
                    let c = g.row != bounds;
                    g.row = bounds;
                    c
                }
                Some(i) => {
                    if g.spans.len() <= i {
                        g.spans.resize(i + 1, Bounds::default());
                    }
                    let c = g.spans[i] != bounds;
                    g.spans[i] = bounds;
                    c
                }
            });
            if changed {
                window.request_animation_frame(); // re-render with the new measurement
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

impl RenderOnce for Tabs {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = cx.theme().colors.clone();
        let primary = self.variant == TabsVariant::Primary;
        let has_icons = self.tabs.iter().any(|t| t.icon.is_some());
        let stacked = primary && has_icons; // icon above label → taller tab
        let height = if stacked { 64.0 } else { 48.0 };
        let handler = self.on_select.map(std::rc::Rc::new);
        let geom = window.use_keyed_state(
            (gpui::ElementId::from(self.id.clone()), "geometry"),
            cx,
            |_, _| TabsGeometry::default(),
        );

        let tabs: Vec<AnyElement> = self
            .tabs
            .into_iter()
            .enumerate()
            .map(|(i, tab)| {
                let selected = i == self.selected;
                let tab_id: gpui::ElementId = (self.id.clone(), i).into();
                // 0.0 = unselected, 1.0 = selected: the label recolors
                let p = transition(
                    (tab_id.clone(), "anim"),
                    if selected { 1.0 } else { 0.0 },
                    duration::MEDIUM,
                    window,
                    cx,
                );
                let selected_fg = if primary { c.primary } else { c.on_surface };
                let fg = lerp_color(c.on_surface_variant, selected_fg, p);
                let handler = handler.clone();

                let content = div()
                    .relative()
                    .h_full()
                    .flex()
                    .when(stacked, |d| d.flex_col().gap(px(2.0)))
                    .when(!stacked, |d| d.flex_row().gap(px(8.0)))
                    .items_center()
                    .justify_center()
                    .px(px(16.0))
                    .when_some(tab.icon, |d, icon| {
                        d.child(Icon::new(icon).size(px(24.0)).color(fg))
                    })
                    .child(tab.label)
                    // the primary indicator hugs the content, so measure it
                    .when(primary, |d| d.child(measure(geom.clone(), Some(i))));

                let el = ripple(
                    div().id(tab_id.clone()),
                    &tab_id,
                    fg.opacity(0.12),
                    px(0.0),
                    window,
                    cx,
                )
                .relative()
                .flex_1()
                .h(px(height))
                .flex()
                .items_center()
                .justify_center()
                .text_color(fg)
                .type_style(type_scale::TITLE_SMALL)
                .cursor_pointer()
                .child(content)
                // the secondary indicator spans the whole tab, so measure the tab
                .when(!primary, |d| d.child(measure(geom.clone(), Some(i))))
                .when_some(handler, |d, h| d.on_click(move |_, w, cx| h(&i, w, cx)));
                focusable(el, vec![], cx).into_any_element()
            })
            .collect();

        // One indicator that slides (position and width) to the selected tab.
        let (row, span) = {
            let g = geom.read(cx);
            (g.row, g.spans.get(self.selected).copied())
        };
        let indicator = span
            .filter(|s| s.size.width > px(0.0) && row.size.width > px(0.0))
            .map(|s| {
                let x = f32::from(s.left() - row.left());
                let w = f32::from(s.size.width);
                let x = transition(
                    (gpui::ElementId::from(self.id.clone()), "ind-x"),
                    x,
                    duration::MEDIUM,
                    window,
                    cx,
                );
                let w = transition(
                    (gpui::ElementId::from(self.id.clone()), "ind-w"),
                    w,
                    duration::MEDIUM,
                    window,
                    cx,
                );
                div()
                    .absolute()
                    .bottom_0()
                    .left(px(x))
                    .w(px(w))
                    .h(px(if primary { 3.0 } else { 2.0 }))
                    .when(primary, |d| d.rounded_t(px(3.0)))
                    .bg(c.primary)
            });

        div()
            .flex()
            .flex_col()
            .w_full()
            // ← / → move focus between tabs (Enter / Space select)
            .on_key_down(|ev: &KeyDownEvent, window, cx| {
                match ev.keystroke.key.as_str() {
                    "left" => window.focus_prev(),
                    "right" => window.focus_next(),
                    _ => return,
                }
                set_keyboard(cx, true);
                cx.stop_propagation();
            })
            .child(
                div()
                    .relative()
                    .flex()
                    .w_full()
                    .children(tabs)
                    .child(measure(geom.clone(), None))
                    .children(indicator),
            )
            .child(div().w_full().h(px(1.0)).bg(c.outline_variant))
    }
}
