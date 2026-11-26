use std::rc::Rc;

use gpui::{
    AnyElement, App, IntoElement, RenderOnce, SharedString, Window, div, prelude::*, px,
    transparent_black,
};

use super::icon::{Icon, IconName};
use crate::animation::{duration, lerp_color, transition};
use crate::interaction::focusable;
use crate::ripple::ripple;
use crate::theme::{ActiveTheme, TypographyExt, shape, type_scale};

type SelectHandler = Rc<dyn Fn(&usize, &mut Window, &mut App) + 'static>;

/// One option of a [`SegmentedButton`].
pub struct Segment {
    label: SharedString,
    icon: Option<IconName>,
}

impl Segment {
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            icon: None,
        }
    }
    /// Icon shown when the segment is not selected (selected segments show a check mark).
    pub fn icon(mut self, icon: IconName) -> Self {
        self.icon = Some(icon);
        self
    }
}

/// Material 3 segmented button. Controlled: pass the selected indices (one for single-select,
/// several for multi-select) and update them from `on_select`, which receives the tapped index.
#[derive(IntoElement)]
pub struct SegmentedButton {
    id: SharedString,
    segments: Vec<Segment>,
    selected: Vec<usize>,
    on_select: Option<SelectHandler>,
    compact: bool,
}

impl SegmentedButton {
    pub fn new(id: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            segments: Vec::new(),
            selected: Vec::new(),
            on_select: None,
            compact: false,
        }
    }
    /// Smaller variant: 32px high instead of 40px, with tighter padding, a smaller label and
    /// a 16px icon. Off by default (the M3 spec size).
    pub fn compact(mut self, compact: bool) -> Self {
        self.compact = compact;
        self
    }
    pub fn segment(mut self, s: Segment) -> Self {
        self.segments.push(s);
        self
    }
    pub fn selected(mut self, selected: impl IntoIterator<Item = usize>) -> Self {
        self.selected = selected.into_iter().collect();
        self
    }
    pub fn on_select(mut self, f: impl Fn(&usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Rc::new(f));
        self
    }
}

impl RenderOnce for SegmentedButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = cx.theme().colors.clone();
        let last = self.segments.len().saturating_sub(1);
        let compact = self.compact;

        let cells: Vec<AnyElement> = self
            .segments
            .into_iter()
            .enumerate()
            .map(|(i, seg)| {
                let selected = self.selected.contains(&i);
                let seg_id: gpui::ElementId = (self.id.clone(), i).into();
                let p = transition(
                    (seg_id.clone(), "anim"),
                    if selected { 1.0 } else { 0.0 },
                    duration::SHORT,
                    window,
                    cx,
                );
                let bg = lerp_color(transparent_black(), c.secondary_container, p);
                let fg = lerp_color(c.on_surface, c.on_secondary_container, p);
                let lead = if selected {
                    Some(IconName::Check)
                } else {
                    seg.icon
                };
                let handler = self.on_select.clone();
                // only the outer corners of the first / last segment are round
                let round = |on: bool| if on { shape::FULL } else { px(0.0) };
                let ripple_radius = gpui::Corners {
                    top_left: round(i == 0),
                    bottom_left: round(i == 0),
                    top_right: round(i == last),
                    bottom_right: round(i == last),
                };

                let el = ripple(
                    div().id(seg_id.clone()),
                    &seg_id,
                    fg.opacity(0.12),
                    ripple_radius,
                    window,
                    cx,
                )
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .gap(px(if compact { 6.0 } else { 8.0 }))
                .h_full()
                .px(px(if compact { 10.0 } else { 12.0 }))
                .bg(bg)
                .text_color(fg)
                .type_style(if compact {
                    type_scale::LABEL_MEDIUM
                } else {
                    type_scale::LABEL_LARGE
                })
                .when(i > 0, |d| d.border_l_1().border_color(c.outline))
                // overflow_hidden only clips to the rectangle, so round the end segments
                // ourselves; otherwise their background pokes out of the pill's corners.
                .when(i == 0, |d| d.rounded_l(shape::FULL))
                .when(i == last, |d| d.rounded_r(shape::FULL))
                .cursor_pointer()
                .when_some(lead, |d, icon| {
                    d.child(
                        Icon::new(icon)
                            .size(px(if compact { 16.0 } else { 18.0 }))
                            .color(fg),
                    )
                })
                .child(seg.label)
                .when_some(handler, |d, h| d.on_click(move |_, w, cx| h(&i, w, cx)));
                focusable(el, vec![], cx).into_any_element()
            })
            .collect();

        div()
            .flex()
            .h(px(if compact { 32.0 } else { 40.0 }))
            .rounded(shape::FULL)
            .border_1()
            .border_color(c.outline)
            .children(cells)
    }
}
