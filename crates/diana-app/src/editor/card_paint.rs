//! Pure-GPUI painting for rendered ` ```card ` link cards (all 5 styles) and their hover action
//! bar. Depends only on `gpui`, `diana-core`, and internal editor/link_card types.

use diana_core::card::CardStyle;
use gpui::{
    App, Bounds, Corners, Edges, Font, FontWeight, Hsla, Pixels, SharedString, TextRun, Window,
    fill, outline, point, px, quad, size,
};

use super::layout::{CARD_ACTION_BAR_WIDTH, CardBox, CardSlot};
use super::style::Palette;
use crate::link_card::FetchState;

const CARD_RADIUS: f32 = 8.0;

/// Paints one rendered link card inside `rect` (already in window coordinates).
#[allow(clippy::too_many_arguments)]
pub(super) fn paint_card(
    window: &mut Window,
    rect: Bounds<Pixels>,
    slot: &CardSlot,
    selected: bool,
    hovered: bool,
    loading_pulse: f32,
    font: &Font,
    mono_font: &Font,
    palette: &Palette,
    text_color: Hsla,
    cx: &mut App,
) {
    let is_loading = slot.fetch_state == FetchState::Loading;
    let pulse = if is_loading { loading_pulse } else { 0.0 };
    let card_bg = if palette.dark {
        Hsla {
            a: (if hovered { 0.14 } else { 0.09 }) + 0.035 * pulse,
            ..text_color
        }
    } else {
        Hsla {
            a: (if hovered { 0.055 } else { 0.03 }) + 0.025 * pulse,
            ..text_color
        }
    };
    let border = if selected {
        palette.caret
    } else if hovered {
        Hsla {
            a: (palette.code_block_border.a * 1.6).min(0.85),
            ..palette.code_block_border
        }
    } else {
        palette.code_block_border
    };
    let muted = if is_loading {
        palette.marker.opacity(0.65 + 0.35 * pulse)
    } else {
        palette.marker
    };

    match slot.style {
        CardStyle::Classic => paint_classic(
            window, rect, slot, card_bg, border, selected, font, mono_font, palette, text_color,
            muted, cx,
        ),
        CardStyle::Compact => paint_compact(
            window, rect, slot, card_bg, border, selected, font, mono_font, palette, text_color,
            muted, cx,
        ),
        CardStyle::Banner => paint_banner(
            window, rect, slot, card_bg, border, selected, font, mono_font, palette, text_color,
            muted, cx,
        ),
        CardStyle::Media => paint_media(
            window, rect, slot, card_bg, border, selected, font, mono_font, palette, text_color,
            muted, cx,
        ),
        CardStyle::Minimal => paint_minimal(
            window, rect, slot, card_bg, hovered, selected, font, mono_font, palette, text_color,
            muted, cx,
        ),
    }

    if is_loading {
        let bar = Bounds::new(
            point(rect.origin.x + px(CARD_RADIUS), rect.origin.y + px(0.5)),
            size(
                (rect.size.width - px(CARD_RADIUS * 2.0)).max(px(0.0)),
                px(2.0),
            ),
        );
        let mut bar_quad = fill(bar, palette.caret.opacity(0.18 + 0.36 * pulse));
        bar_quad.corner_radii = Corners::all(px(1.0));
        window.paint_quad(bar_quad);
    }

    if selected {
        let ring = Bounds::new(
            point(rect.origin.x - px(2.0), rect.origin.y - px(2.0)),
            size(rect.size.width + px(4.0), rect.size.height + px(4.0)),
        );
        window.paint_quad(outline(ring, palette.caret, gpui::BorderStyle::Solid));
    }
}

/// Paints the hover action bar (`Edit | Refresh | Copy`) in the top-right corner of a card.
pub(super) fn paint_card_actions(
    window: &mut Window,
    bar: Bounds<Pixels>,
    font: &Font,
    palette: &Palette,
    text_color: Hsla,
    cx: &mut App,
) {
    let bg = palette.drag_background;
    window.paint_quad(quad(
        bar,
        Corners::all(px(6.0)),
        bg,
        Edges::all(px(1.0)),
        palette.code_block_border,
        gpui::BorderStyle::Solid,
    ));

    let third = px(CARD_ACTION_BAR_WIDTH / 3.0);
    let labels = [
        crate::i18n::tr("card_action_edit"),
        crate::i18n::tr("card_action_refresh"),
        crate::i18n::tr("card_action_copy"),
    ];
    for (idx, label) in labels.iter().enumerate() {
        let seg_x = bar.origin.x + third * idx as f32;
        if idx > 0 {
            window.paint_quad(fill(
                Bounds::new(
                    point(seg_x, bar.origin.y + px(4.0)),
                    size(px(1.0), bar.size.height - px(8.0)),
                ),
                palette.code_block_border,
            ));
        }
        let shaped = shape_single(
            window,
            label,
            px(11.0),
            font,
            FontWeight::MEDIUM,
            text_color,
        );
        let tw = shaped.width;
        let tx = seg_x + ((third - tw) * 0.5).max(px(2.0));
        let ty = bar.origin.y + ((bar.size.height - px(14.0)) * 0.5).max(px(2.0));
        let _ = shaped.paint(
            point(tx, ty),
            px(14.0),
            gpui::TextAlign::Left,
            None,
            window,
            cx,
        );
    }
}

/// Convenience helper for converting content-space `CardBox::action_bar_rect` to window space.
pub(super) fn window_action_bar(cbox: &CardBox, origin: gpui::Point<Pixels>) -> Bounds<Pixels> {
    let rel = cbox.action_bar_rect();
    Bounds::new(
        point(origin.x + rel.origin.x, origin.y + rel.origin.y),
        rel.size,
    )
}

#[allow(clippy::too_many_arguments)]
fn paint_classic(
    window: &mut Window,
    rect: Bounds<Pixels>,
    slot: &CardSlot,
    card_bg: Hsla,
    border: Hsla,
    _selected: bool,
    font: &Font,
    mono_font: &Font,
    palette: &Palette,
    text_color: Hsla,
    muted: Hsla,
    cx: &mut App,
) {
    paint_card_frame(window, rect, card_bg, border, px(CARD_RADIUS));

    let show_cover = slot.cover.is_some() && f32::from(rect.size.width) >= 360.0;
    let cover_w = if show_cover { px(136.0) } else { px(0.0) };
    let text_w = (rect.size.width - cover_w - px(28.0)).max(px(80.0));
    let pad_x = px(14.0);
    let pad_y = px(12.0);

    let title = card_title_text(slot);
    paint_truncated_line(
        window,
        &title,
        point(rect.origin.x + pad_x, rect.origin.y + pad_y),
        text_w,
        px(14.0),
        px(19.0),
        font,
        FontWeight::SEMIBOLD,
        text_color,
        cx,
    );

    if let Some(desc) = card_desc_text(slot) {
        paint_two_lines(
            window,
            &desc,
            point(rect.origin.x + pad_x, rect.origin.y + pad_y + px(22.0)),
            text_w,
            px(12.5),
            px(17.0),
            font,
            muted,
            cx,
        );
    }

    let foot_y = rect.origin.y + rect.size.height - px(26.0);
    paint_footer(
        window,
        point(rect.origin.x + pad_x, foot_y),
        text_w,
        slot,
        mono_font,
        palette,
        muted,
        cx,
    );

    if show_cover && let Some(cover) = &slot.cover {
        let img_rect = Bounds::new(
            point(
                rect.origin.x + rect.size.width - cover_w,
                rect.origin.y + px(1.0),
            ),
            size(cover_w - px(1.0), rect.size.height - px(2.0)),
        );
        paint_cover_image(
            window,
            img_rect,
            cover,
            Corners {
                top_left: px(0.0),
                top_right: px(CARD_RADIUS - 1.0),
                bottom_right: px(CARD_RADIUS - 1.0),
                bottom_left: px(0.0),
            },
        );
        window.paint_quad(fill(
            Bounds::new(
                point(img_rect.origin.x, rect.origin.y + px(1.0)),
                size(px(1.0), rect.size.height - px(2.0)),
            ),
            palette.code_block_border,
        ));
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_compact(
    window: &mut Window,
    rect: Bounds<Pixels>,
    slot: &CardSlot,
    card_bg: Hsla,
    border: Hsla,
    _selected: bool,
    font: &Font,
    mono_font: &Font,
    palette: &Palette,
    text_color: Hsla,
    muted: Hsla,
    cx: &mut App,
) {
    paint_card_frame(window, rect, card_bg, border, px(7.0));
    let cy = rect.origin.y + (rect.size.height - px(16.0)) * 0.5;
    paint_favicon(
        window,
        point(rect.origin.x + px(12.0), cy),
        px(16.0),
        slot,
        font,
        palette,
        cx,
    );

    let host = format!("{} ↗", slot.data.host());
    let host_shaped = shape_single(
        window,
        &host,
        px(12.0),
        mono_font,
        FontWeight::NORMAL,
        muted,
    );
    let host_w = host_shaped.width.min(rect.size.width * 0.35);
    let title_x = rect.origin.x + px(36.0);
    let title_w = (rect.size.width - px(56.0) - host_w).max(px(60.0));
    let title = card_title_text(slot);
    paint_truncated_line(
        window,
        &title,
        point(title_x, rect.origin.y + (rect.size.height - px(18.0)) * 0.5),
        title_w,
        px(13.5),
        px(18.0),
        font,
        FontWeight::MEDIUM,
        text_color,
        cx,
    );

    let host_x = rect.origin.x + rect.size.width - host_w - px(12.0);
    paint_truncated_line(
        window,
        &host,
        point(host_x, rect.origin.y + (rect.size.height - px(16.0)) * 0.5),
        host_w,
        px(12.0),
        px(16.0),
        mono_font,
        FontWeight::NORMAL,
        muted,
        cx,
    );
}

#[allow(clippy::too_many_arguments)]
fn paint_banner(
    window: &mut Window,
    rect: Bounds<Pixels>,
    slot: &CardSlot,
    card_bg: Hsla,
    border: Hsla,
    _selected: bool,
    font: &Font,
    mono_font: &Font,
    palette: &Palette,
    text_color: Hsla,
    muted: Hsla,
    cx: &mut App,
) {
    paint_card_frame(window, rect, card_bg, border, px(CARD_RADIUS));
    let banner_h = if slot.cover.is_some() {
        px(136.0)
    } else {
        px(0.0)
    };
    if let Some(cover) = &slot.cover {
        let img_rect = Bounds::new(
            point(rect.origin.x + px(1.0), rect.origin.y + px(1.0)),
            size(rect.size.width - px(2.0), banner_h - px(1.0)),
        );
        paint_cover_image(
            window,
            img_rect,
            cover,
            Corners {
                top_left: px(CARD_RADIUS - 1.0),
                top_right: px(CARD_RADIUS - 1.0),
                bottom_right: px(0.0),
                bottom_left: px(0.0),
            },
        );
        window.paint_quad(fill(
            Bounds::new(
                point(rect.origin.x + px(1.0), rect.origin.y + banner_h),
                size(rect.size.width - px(2.0), px(1.0)),
            ),
            palette.code_block_border,
        ));
    }

    let pad_x = px(14.0);
    let text_top = rect.origin.y + banner_h + px(10.0);
    let text_w = (rect.size.width - pad_x * 2.0).max(px(80.0));
    let title = card_title_text(slot);
    paint_truncated_line(
        window,
        &title,
        point(rect.origin.x + pad_x, text_top),
        text_w,
        px(14.0),
        px(19.0),
        font,
        FontWeight::SEMIBOLD,
        text_color,
        cx,
    );
    if let Some(desc) = card_desc_text(slot) {
        paint_truncated_line(
            window,
            &desc,
            point(rect.origin.x + pad_x, text_top + px(22.0)),
            text_w,
            px(12.5),
            px(17.0),
            font,
            FontWeight::NORMAL,
            muted,
            cx,
        );
    }
    paint_footer(
        window,
        point(
            rect.origin.x + pad_x,
            rect.origin.y + rect.size.height - px(24.0),
        ),
        text_w,
        slot,
        mono_font,
        palette,
        muted,
        cx,
    );
}

#[allow(clippy::too_many_arguments)]
fn paint_media(
    window: &mut Window,
    rect: Bounds<Pixels>,
    slot: &CardSlot,
    card_bg: Hsla,
    border: Hsla,
    _selected: bool,
    font: &Font,
    mono_font: &Font,
    palette: &Palette,
    text_color: Hsla,
    muted: Hsla,
    cx: &mut App,
) {
    paint_card_frame(window, rect, card_bg, border, px(10.0));
    let pad = px(10.0);
    let thumb = px(68.0);
    let has_cover = slot.cover.is_some();
    let text_x = if has_cover {
        rect.origin.x + pad + thumb + px(12.0)
    } else {
        rect.origin.x + px(14.0)
    };
    let text_w = (rect.origin.x + rect.size.width - text_x - px(14.0)).max(px(80.0));

    if let Some(cover) = &slot.cover {
        let img_rect = Bounds::new(
            point(rect.origin.x + pad, rect.origin.y + pad),
            size(thumb, thumb),
        );
        paint_cover_image(window, img_rect, cover, Corners::all(px(7.0)));
        window.paint_quad(quad(
            img_rect,
            Corners::all(px(7.0)),
            gpui::transparent_black(),
            Edges::all(px(1.0)),
            palette.code_block_border,
            gpui::BorderStyle::Solid,
        ));
    }

    let title = card_title_text(slot);
    paint_truncated_line(
        window,
        &title,
        point(text_x, rect.origin.y + px(12.0)),
        text_w,
        px(14.0),
        px(19.0),
        font,
        FontWeight::SEMIBOLD,
        text_color,
        cx,
    );
    if let Some(desc) = card_desc_text(slot) {
        paint_truncated_line(
            window,
            &desc,
            point(text_x, rect.origin.y + px(34.0)),
            text_w,
            px(12.5),
            px(17.0),
            font,
            FontWeight::NORMAL,
            muted,
            cx,
        );
    }
    paint_footer(
        window,
        point(text_x, rect.origin.y + rect.size.height - px(24.0)),
        text_w,
        slot,
        mono_font,
        palette,
        muted,
        cx,
    );
}

#[allow(clippy::too_many_arguments)]
fn paint_minimal(
    window: &mut Window,
    rect: Bounds<Pixels>,
    slot: &CardSlot,
    card_bg: Hsla,
    hovered: bool,
    _selected: bool,
    font: &Font,
    mono_font: &Font,
    palette: &Palette,
    text_color: Hsla,
    muted: Hsla,
    cx: &mut App,
) {
    if hovered {
        window.paint_quad(quad(
            rect,
            Corners {
                top_left: px(0.0),
                top_right: px(6.0),
                bottom_right: px(6.0),
                bottom_left: px(0.0),
            },
            card_bg,
            Edges::all(px(0.0)),
            gpui::transparent_black(),
            gpui::BorderStyle::Solid,
        ));
    }
    // Left accent bar
    window.paint_quad(fill(
        Bounds::new(
            point(rect.origin.x, rect.origin.y + px(3.0)),
            size(px(3.0), rect.size.height - px(6.0)),
        ),
        palette.caret,
    ));

    let text_x = rect.origin.x + px(14.0);
    let text_w = (rect.size.width - px(20.0)).max(px(80.0));
    let host = format!("{} ↗", slot.data.host());
    let host_shaped = shape_single(
        window,
        &host,
        px(12.0),
        mono_font,
        FontWeight::NORMAL,
        palette.link,
    );
    let host_w = host_shaped.width.min(text_w * 0.4);
    let title_w = (text_w - host_w - px(10.0)).max(px(60.0));

    let title = card_title_text(slot);
    paint_truncated_line(
        window,
        &title,
        point(text_x, rect.origin.y + px(8.0)),
        title_w,
        px(14.0),
        px(19.0),
        font,
        FontWeight::SEMIBOLD,
        text_color,
        cx,
    );
    let host_x =
        (text_x + title_w + px(8.0)).min(rect.origin.x + rect.size.width - host_w - px(8.0));
    paint_truncated_line(
        window,
        &host,
        point(host_x, rect.origin.y + px(10.0)),
        host_w,
        px(12.0),
        px(16.0),
        mono_font,
        FontWeight::NORMAL,
        palette.link,
        cx,
    );

    if let Some(desc) = card_desc_text(slot) {
        paint_truncated_line(
            window,
            &desc,
            point(text_x, rect.origin.y + px(32.0)),
            text_w,
            px(12.5),
            px(17.0),
            font,
            FontWeight::NORMAL,
            muted,
            cx,
        );
    }
}

fn paint_card_frame(
    window: &mut Window,
    rect: Bounds<Pixels>,
    bg: Hsla,
    border: Hsla,
    radius: Pixels,
) {
    window.paint_quad(quad(
        rect,
        Corners::all(radius),
        bg,
        Edges::all(px(1.0)),
        border,
        gpui::BorderStyle::Solid,
    ));
}

fn paint_cover_image(
    window: &mut Window,
    rect: Bounds<Pixels>,
    cover: &crate::link_card::CardImage,
    radii: Corners<Pixels>,
) {
    let _ = window.paint_image(rect, rect, radii, cover.data.clone(), 0, false);
}

#[allow(clippy::too_many_arguments)]
fn paint_footer(
    window: &mut Window,
    origin: gpui::Point<Pixels>,
    max_width: Pixels,
    slot: &CardSlot,
    mono_font: &Font,
    palette: &Palette,
    muted: Hsla,
    cx: &mut App,
) {
    paint_favicon(window, origin, px(14.0), slot, mono_font, palette, cx);
    let host = match slot.fetch_state {
        FetchState::Loading => {
            format!("{} · {}", slot.data.host(), crate::i18n::tr("card_loading"))
        }
        FetchState::Failed => format!("{} · {}", slot.data.host(), crate::i18n::tr("card_offline")),
        FetchState::Idle => slot.data.host(),
    };
    paint_truncated_line(
        window,
        &host,
        point(origin.x + px(20.0), origin.y),
        (max_width - px(20.0)).max(px(40.0)),
        px(11.5),
        px(15.0),
        mono_font,
        FontWeight::NORMAL,
        muted,
        cx,
    );
}

fn paint_favicon(
    window: &mut Window,
    origin: gpui::Point<Pixels>,
    size_px: Pixels,
    slot: &CardSlot,
    font: &Font,
    palette: &Palette,
    cx: &mut App,
) {
    let rect = Bounds::new(origin, size(size_px, size_px));
    if let Some(fav) = &slot.favicon {
        let _ = window.paint_image(
            rect,
            rect,
            Corners::all(px(3.0)),
            fav.data.clone(),
            0,
            false,
        );
        return;
    }
    let badge_bg = Hsla {
        a: 0.16,
        ..palette.caret
    };
    window.paint_quad(quad(
        rect,
        Corners::all(px(3.0)),
        badge_bg,
        Edges::all(px(0.0)),
        gpui::transparent_black(),
        gpui::BorderStyle::Solid,
    ));
    let initial: String = slot
        .data
        .host()
        .trim_start_matches("www.")
        .chars()
        .next()
        .unwrap_or('L')
        .to_uppercase()
        .collect();
    let shaped = shape_single(
        window,
        &initial,
        px(10.0),
        font,
        FontWeight::BOLD,
        palette.caret,
    );
    let tx = origin.x + ((size_px - shaped.width) * 0.5).max(px(1.0));
    let ty = origin.y + ((size_px - px(12.0)) * 0.5).max(px(0.0));
    let _ = shaped.paint(
        point(tx, ty),
        px(12.0),
        gpui::TextAlign::Left,
        None,
        window,
        cx,
    );
}

fn card_title_text(slot: &CardSlot) -> String {
    slot.data.display_title()
}

fn card_desc_text(slot: &CardSlot) -> Option<String> {
    if let Some(d) = slot
        .data
        .desc
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Some(d.to_owned());
    }
    match slot.fetch_state {
        FetchState::Loading => Some(slot.data.url.clone()),
        FetchState::Failed => Some(slot.data.url.clone()),
        FetchState::Idle => None,
    }
}

fn shape_single(
    window: &mut Window,
    text: &str,
    font_size: Pixels,
    font: &Font,
    weight: FontWeight,
    color: Hsla,
) -> gpui::ShapedLine {
    let mut f = font.clone();
    f.weight = weight;
    let run = TextRun {
        len: text.len(),
        font: f,
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    window
        .text_system()
        .shape_line(SharedString::from(text.to_owned()), font_size, &[run], None)
}

#[allow(clippy::too_many_arguments)]
fn paint_truncated_line(
    window: &mut Window,
    text: &str,
    origin: gpui::Point<Pixels>,
    max_width: Pixels,
    font_size: Pixels,
    line_height: Pixels,
    font: &Font,
    weight: FontWeight,
    color: Hsla,
    cx: &mut App,
) {
    let shaped = shape_single(window, text, font_size, font, weight, color);
    if shaped.width <= max_width {
        let _ = shaped.paint(origin, line_height, gpui::TextAlign::Left, None, window, cx);
        return;
    }
    // Truncate cleanly with ellipsis so it never overflows the card bounds.
    let chars: Vec<char> = text.chars().collect();
    let mut lo = 0usize;
    let mut hi = chars.len();
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        let mut cand: String = chars[..mid].iter().collect();
        cand.push('…');
        if shape_single(window, &cand, font_size, font, weight, color).width <= max_width {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    let mut truncated: String = chars[..lo].iter().collect();
    truncated.push('…');
    let final_line = shape_single(window, &truncated, font_size, font, weight, color);
    let _ = final_line.paint(origin, line_height, gpui::TextAlign::Left, None, window, cx);
}

#[allow(clippy::too_many_arguments)]
fn paint_two_lines(
    window: &mut Window,
    text: &str,
    origin: gpui::Point<Pixels>,
    max_width: Pixels,
    font_size: Pixels,
    line_height: Pixels,
    font: &Font,
    color: Hsla,
    cx: &mut App,
) {
    let first = shape_single(window, text, font_size, font, FontWeight::NORMAL, color);
    if first.width <= max_width {
        let _ = first.paint(origin, line_height, gpui::TextAlign::Left, None, window, cx);
        return;
    }
    let chars: Vec<char> = text.chars().collect();
    let mut lo = 1usize;
    let mut hi = chars.len();
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        let cand: String = chars[..mid].iter().collect();
        if shape_single(window, &cand, font_size, font, FontWeight::NORMAL, color).width
            <= max_width
        {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    let line1: String = chars[..lo].iter().collect();
    let rest: String = chars[lo..].iter().collect();
    let l1 = shape_single(window, &line1, font_size, font, FontWeight::NORMAL, color);
    let _ = l1.paint(origin, line_height, gpui::TextAlign::Left, None, window, cx);
    let rest_trimmed = rest.trim_start();
    if !rest_trimmed.is_empty() {
        paint_truncated_line(
            window,
            rest_trimmed,
            point(origin.x, origin.y + line_height),
            max_width,
            font_size,
            line_height,
            font,
            FontWeight::NORMAL,
            color,
            cx,
        );
    }
}
