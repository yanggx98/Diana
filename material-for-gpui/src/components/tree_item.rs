use gpui::{
    App, ClickEvent, ElementId, IntoElement, Pixels, RenderOnce, SharedString, Window, div,
    prelude::*, px, transparent_black,
};

use super::icon::{Icon, IconName};
use crate::interaction::focusable;
use crate::ripple::ripple;
use crate::theme::{ActiveTheme, TypographyExt, shape, type_scale};

type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

/// Height of one row, including the 2px of breathing room above and below the pill.
const ROW_HEIGHT: f32 = 36.0;
const PILL_HEIGHT: f32 = 32.0;
// The pill has a 2px margin above it and 2px below it inside the row.
const _: () = assert!(PILL_HEIGHT + 2.0 * 2.0 <= ROW_HEIGHT);
/// Horizontal indent added per nesting level.
const INDENT: f32 = 20.0;
/// Space between the row edge and the pill.
const GUTTER: f32 = 4.0;
/// Width of the expand / collapse chevron.
const CHEVRON: f32 = 18.0;
/// Inner left padding of the pill.
const PILL_PAD: f32 = 6.0;
const GUIDE_WIDTH: f32 = 1.5;

/// x of the vertical guide line drawn for nesting `level` (1 = the children of a top-level
/// folder). It runs through the center of the parent row's chevron.
fn guide_x(level: usize) -> f32 {
    GUTTER + (level - 1) as f32 * INDENT + PILL_PAD + CHEVRON / 2.0 - GUIDE_WIDTH / 2.0
}

/// One row of a tree (a file tree, an outline): an indented pill with an optional expand
/// chevron, an icon and a label. Rows stack with no gap, so the guide lines each row draws on
/// its left join into continuous vertical lines.
///
/// The tree itself is up to the caller: render only the visible rows, in order, and keep the
/// expanded set in your own state (the row is controlled, like [`crate::components::Switch`]).
#[derive(IntoElement)]
pub struct TreeItem {
    id: ElementId,
    label: SharedString,
    depth: usize,
    icon: IconName,
    expanded: Option<bool>,
    selected: bool,
    corner: Pixels,
    on_click: Option<ClickHandler>,
}

impl TreeItem {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>, icon: IconName) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            depth: 0,
            icon,
            expanded: None,
            selected: false,
            corner: shape::FULL,
            on_click: None,
        }
    }

    /// Corner radius of the row's pill (hover, ripple and selection), `shape::FULL` by default.
    pub fn corner(mut self, corner: Pixels) -> Self {
        self.corner = corner;
        self
    }

    /// Nesting level, 0 for top-level rows.
    pub fn depth(mut self, depth: usize) -> Self {
        self.depth = depth;
        self
    }

    /// Marks the row as having children: `Some(true)` shows a down chevron, `Some(false)` a
    /// right chevron. `None` (the default) is a leaf and gets blank space of the same width.
    pub fn expanded(mut self, expanded: Option<bool>) -> Self {
        self.expanded = expanded;
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub fn on_click(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Box::new(f));
        self
    }
}

impl RenderOnce for TreeItem {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = cx.theme().colors.clone();
        let (bg, fg) = if self.selected {
            (c.secondary_container, c.on_secondary_container)
        } else {
            (transparent_black(), c.on_surface)
        };
        let accent = self.selected || self.expanded == Some(true);
        let icon_color = if accent {
            c.primary
        } else {
            c.on_surface_variant
        };

        let id = self.id.clone();
        let pill = ripple(
            div().id(self.id),
            &id,
            fg.opacity(0.12),
            self.corner,
            window,
            cx,
        )
        .flex()
        .flex_1()
        .min_w(px(0.0))
        .items_center()
        .gap(px(6.0))
        .h(px(PILL_HEIGHT))
        .mt(px(2.0))
        .ml(px(GUTTER + self.depth as f32 * INDENT))
        .mr(px(GUTTER))
        .pl(px(PILL_PAD))
        .pr(px(12.0))
        .rounded(self.corner)
        .bg(bg)
        .text_color(fg)
        .type_style(type_scale::BODY_MEDIUM)
        .child(match self.expanded {
            Some(open) => {
                let chevron = if open {
                    IconName::ExpandMore
                } else {
                    IconName::ChevronRight
                };
                Icon::new(chevron)
                    .size(px(CHEVRON))
                    .color(c.on_surface_variant)
                    .into_any_element()
            }
            None => div().w(px(CHEVRON)).flex_none().into_any_element(),
        })
        .child(Icon::new(self.icon).size(px(20.0)).color(icon_color))
        .child(div().flex_1().min_w(px(0.0)).truncate().child(self.label));

        let mut pill = focusable(pill.cursor_pointer(), vec![], cx);
        if let Some(handler) = self.on_click {
            pill = pill.on_click(move |e, w, cx| handler(e, w, cx));
        }

        div()
            .relative()
            .flex()
            .w_full()
            .h(px(ROW_HEIGHT))
            .children((1..=self.depth).map(|level| {
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(px(guide_x(level)))
                    .w(px(GUIDE_WIDTH))
                    .bg(c.outline_variant)
            }))
            .child(pill)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guide_runs_through_the_parent_chevron_center() {
        // A child at depth d sits under the folder at depth d - 1, whose pill starts at
        // GUTTER + (d - 1) * INDENT; its chevron is centered CHEVRON / 2 after the padding.
        for depth in 1..5usize {
            let parent_pill_left = GUTTER + (depth - 1) as f32 * INDENT;
            let chevron_center = parent_pill_left + PILL_PAD + CHEVRON / 2.0;
            let guide_center = guide_x(depth) + GUIDE_WIDTH / 2.0;
            assert!((chevron_center - guide_center).abs() < f32::EPSILON);
        }
    }
}
