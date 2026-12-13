use super::*;

/// Vertical spotlight band `(top, bottom)` in editor-local coordinates covering the active block
/// (or the blocks spanned by a multi-block selection), with boundaries placed at the exact
/// midpoint of the whitespace gap between adjacent blocks/lines so no glyphs are ever clipped.
pub(in crate::editor::element) fn focus_band(
    layout: &EditorLayout,
    selection: diana_core::Selection,
) -> Option<(Pixels, Pixels)> {
    let range = selection.range();
    let first_line = layout.line_for_index(range.start)?;
    let last_line = layout.line_for_index(range.end).unwrap_or(first_line);
    let (lo, hi) = (first_line.min(last_line), first_line.max(last_line));

    let start_block = layout
        .block_boxes
        .iter()
        .find(|b| b.first <= lo && lo <= b.last);
    let end_block = layout
        .block_boxes
        .iter()
        .find(|b| b.first <= hi && hi <= b.last);

    let lo_line = start_block.map_or(lo, |b| b.first);
    let hi_line = end_block.map_or(hi, |b| b.last);
    let cur_top = start_block.map_or_else(|| layout.lines[lo].y, |b| b.top);
    let cur_bottom = end_block.map_or_else(
        || layout.lines[hi].y + layout.lines[hi].height,
        |b| b.bottom,
    );

    let band_top = if lo_line > 0 {
        let prev_line = lo_line - 1;
        let prev_bottom = layout
            .block_boxes
            .iter()
            .find(|b| b.first <= prev_line && prev_line <= b.last)
            .map(|b| b.bottom)
            .unwrap_or_else(|| layout.lines[prev_line].y + layout.lines[prev_line].height);
        ((prev_bottom + cur_top) * 0.5)
            .min(cur_top)
            .max(Pixels::ZERO)
    } else {
        (cur_top - px(6.0)).max(Pixels::ZERO)
    };

    let band_bottom = if hi_line + 1 < layout.lines.len() {
        let next_line = hi_line + 1;
        let next_top = layout
            .block_boxes
            .iter()
            .find(|b| b.first <= next_line && next_line <= b.last)
            .map(|b| b.top)
            .unwrap_or_else(|| layout.lines[next_line].y);
        ((cur_bottom + next_top) * 0.5).max(cur_bottom)
    } else {
        cur_bottom + px(6.0)
    };

    Some((band_top, band_bottom))
}

/// Paints crisp tinted veils and optional 1 px divider lines above and below the focused block
/// band so unfocused content recedes cleanly without clipping adjacent lines.
pub(in crate::editor::element) fn paint_focus_dim(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    band_top: Pixels,
    band_bottom: Pixels,
    alpha: f32,
    cfg: crate::editor::TypewriterDim,
    palette: &Palette,
) {
    let visible = window.content_mask().bounds;
    let dim_op = cfg.dim_opacity * alpha;
    let shade_op = if palette.dark {
        (cfg.shade_opacity * 3.2).min(0.45) * alpha
    } else {
        cfg.shade_opacity * alpha
    };
    if dim_op <= 0.005 && shade_op <= 0.002 && !cfg.divider {
        return;
    }
    let shade_color = if palette.dark {
        gpui::black().opacity(shade_op)
    } else {
        gpui::hsla(0.61, 0.25, 0.12, shade_op)
    };
    let top_win = bounds.origin.y + band_top;
    let bot_win = bounds.origin.y + band_bottom;
    let x = visible.origin.x;
    let w = visible.size.width;

    if top_win > visible.top() {
        let h = (top_win - visible.top()).min(visible.size.height);
        if h > Pixels::ZERO {
            let rect = Bounds::new(point(x, visible.top()), size(w, h));
            if dim_op > 0.005 {
                window.paint_quad(fill(rect, palette.background.opacity(dim_op)));
            }
            if shade_op > 0.002 {
                window.paint_quad(fill(rect, shade_color));
            }
        }
    }

    if bot_win < visible.bottom() {
        let y0 = bot_win.max(visible.top());
        let h = visible.bottom() - y0;
        if h > Pixels::ZERO {
            let rect = Bounds::new(point(x, y0), size(w, h));
            if dim_op > 0.005 {
                window.paint_quad(fill(rect, palette.background.opacity(dim_op)));
            }
            if shade_op > 0.002 {
                window.paint_quad(fill(rect, shade_color));
            }
        }
    }

    if cfg.divider && alpha > 0.01 {
        let line_color = palette.rule.opacity(0.65 * alpha);
        if top_win >= visible.top() && top_win <= visible.bottom() {
            window.paint_quad(fill(
                Bounds::new(point(x, top_win), size(w, px(1.0))),
                line_color,
            ));
        }
        if bot_win >= visible.top() && bot_win <= visible.bottom() {
            window.paint_quad(fill(
                Bounds::new(point(x, bot_win), size(w, px(1.0))),
                line_color,
            ));
        }
    }
}
