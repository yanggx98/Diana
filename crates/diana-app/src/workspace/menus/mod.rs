use super::*;

mod block;
mod callout;
mod link;
mod quick_insert;
mod selection;
mod slash;
mod table;

fn card_style_label(style: Option<diana_core::card::CardStyle>) -> &'static str {
    match style {
        None => "card_menu_style_default",
        Some(diana_core::card::CardStyle::Classic) => "card_style_classic",
        Some(diana_core::card::CardStyle::Compact) => "card_style_compact",
        Some(diana_core::card::CardStyle::Banner) => "card_style_banner",
        Some(diana_core::card::CardStyle::Media) => "card_style_media",
        Some(diana_core::card::CardStyle::Minimal) => "card_style_minimal",
    }
}

fn callout_fold_label(fold: CalloutFold) -> &'static str {
    match fold {
        CalloutFold::None => "callout_fold_none",
        CalloutFold::Expanded => "callout_fold_expanded",
        CalloutFold::Collapsed => "callout_fold_collapsed",
    }
}

fn callout_kind_label(kind: &str) -> SharedString {
    let key = format!("callout_kind.{}", kind.to_ascii_lowercase());
    i18n::translation(&key).map_or_else(|| kind.to_owned().into(), SharedString::from)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum BlockMenuY {
    Top(Pixels),
    Bottom(Pixels),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct BlockMenuPlacement {
    pub(super) x: Pixels,
    pub(super) y: BlockMenuY,
    pub(super) max_height: Pixels,
    slide_x: Pixels,
    slide_y: Pixels,
}

pub(super) fn place_block_menu(
    at: Point<Pixels>,
    block_bounds: Option<(Pixels, Pixels)>,
    view: gpui::Size<Pixels>,
    width: Pixels,
) -> BlockMenuPlacement {
    let margin = px(8.0);
    let side_gap = px(16.0);
    let block_gap = px(6.0);
    let max_window_h = (view.height - margin * 2.0).max(px(0.0));
    let preferred_h = px(240.0).min(max_window_h);
    let min_usable_h = px(140.0).min(max_window_h);

    // Pop out to the left of the handle with comfortable breathing room so it doesn't touch
    // the handle pill or cover the highlighted block; fall back above/below the block if narrow.
    if at.x >= width + side_gap + margin {
        let x = at.x - width - side_gap;
        let top = at.y.max(margin);
        let space_below = (view.height - top - margin).max(px(0.0));
        let (y, max_height) = if space_below >= preferred_h {
            (BlockMenuY::Top(top), space_below)
        } else {
            // Anchor to the bottom edge so shorter menus sit near the handle instead of floating high.
            (BlockMenuY::Bottom(margin), max_window_h)
        };
        return BlockMenuPlacement {
            x,
            y,
            max_height,
            slide_x: px(12.0),
            slide_y: px(0.0),
        };
    }

    let x =
        at.x.min((view.width - width - margin).max(margin))
            .max(margin);
    let (block_top, block_bottom) = block_bounds.unwrap_or((at.y, at.y + px(28.0)));
    let below_top = (block_bottom + block_gap).max(margin);
    let space_below = (view.height - below_top - margin).max(px(0.0));
    let above_bottom = (block_top - block_gap).min(view.height - margin);
    let space_above = (above_bottom - margin).max(px(0.0));
    let bottom_anchor = (view.height - above_bottom).max(margin);

    if space_below >= preferred_h {
        BlockMenuPlacement {
            x,
            y: BlockMenuY::Top(below_top),
            max_height: space_below,
            slide_x: px(0.0),
            slide_y: px(-8.0),
        }
    } else if space_above >= preferred_h {
        // Anchor the menu's bottom edge to `block_top - block_gap` so it sits flush above the
        // block regardless of the active page's actual height.
        BlockMenuPlacement {
            x,
            y: BlockMenuY::Bottom(bottom_anchor),
            max_height: space_above,
            slide_x: px(0.0),
            slide_y: px(8.0),
        }
    } else if space_below.max(space_above) < min_usable_h {
        let top = at.y.max(margin);
        let space_from_click = (view.height - top - margin).max(px(0.0));
        let (y, max_height, slide_y) = if space_from_click >= min_usable_h {
            (BlockMenuY::Top(top), space_from_click, px(-8.0))
        } else {
            (BlockMenuY::Bottom(margin), max_window_h, px(8.0))
        };
        BlockMenuPlacement {
            x,
            y,
            max_height,
            slide_x: px(0.0),
            slide_y,
        }
    } else if space_below >= space_above {
        BlockMenuPlacement {
            x,
            y: BlockMenuY::Top(below_top),
            max_height: space_below,
            slide_x: px(0.0),
            slide_y: px(-8.0),
        }
    } else {
        BlockMenuPlacement {
            x,
            y: BlockMenuY::Bottom(bottom_anchor),
            max_height: space_above,
            slide_x: px(0.0),
            slide_y: px(8.0),
        }
    }
}

fn block_menu_row(
    id: impl Into<ElementId>,
    icon_name: IconName,
    label: impl Into<SharedString>,
    cx: &App,
) -> gpui::Stateful<gpui::Div> {
    let t = cx.theme();
    let hover = t.list_hover;
    h_flex()
        .id(id)
        .w_full()
        .h(px(28.0))
        .px_2()
        .gap_2()
        .items_center()
        .rounded(t.radius)
        .cursor_pointer()
        .text_sm()
        .hover(move |d| d.bg(hover))
        .child(icon(icon_name))
        .child(div().flex_1().min_w(px(0.0)).truncate().child(label.into()))
}
