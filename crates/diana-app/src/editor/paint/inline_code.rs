use super::*;

/// Paints rounded pill backgrounds behind inline `` `code` `` spans.
pub(in crate::editor::element) fn paint_line_inline_code(
    window: &mut Window,
    display: &LineDisplay,
    shaped: &WrappedLine,
    origin: Point<Pixels>,
    line_height: Pixels,
    palette: &Palette,
) {
    let mut ranges: Vec<Range<usize>> = Vec::new();
    for run in &display.runs {
        if !run.style.code || run.style.marker || run.style.block_code || run.range.is_empty() {
            continue;
        }
        if let Some(last) = ranges.last_mut()
            && last.end == run.range.start
        {
            last.end = run.range.end;
        } else {
            ranges.push(run.range.clone());
        }
    }
    if ranges.is_empty() {
        return;
    }
    let lh = line_height;
    let lh_f = f32::from(lh).max(1.0);
    let inset_y = (lh_f * 0.13).clamp(1.5, 4.0);
    let pad_x = 2.5_f32;
    let border = hsla(
        palette.code_block_border.h,
        palette.code_block_border.s,
        palette.code_block_border.l,
        palette.code_block_border.a * 0.55,
    );
    let paint_pill = |window: &mut Window, x: Pixels, y: Pixels, w: Pixels| {
        let rect = Bounds::new(
            point(x - px(pad_x), y + px(inset_y)),
            size(w + px(pad_x * 2.0), px((lh_f - inset_y * 2.0).max(2.0))),
        );
        window.paint_quad(quad(
            rect,
            px(4.5),
            palette.code_background,
            Edges::all(px(1.0)),
            border,
            BorderStyle::Solid,
        ));
    };
    for range in ranges {
        for (start, width) in inline_code_segments(shaped, range, lh) {
            paint_pill(window, origin.x + start.x, origin.y + start.y, width);
        }
    }
}

/// Intersect the code's byte range with each shaped row. At a wrap, the same
/// byte offset ends the preceding row and begins the next.
pub(in crate::editor::element) fn inline_code_segments(
    shaped: &WrappedLine,
    range: Range<usize>,
    line_height: Pixels,
) -> impl Iterator<Item = (Point<Pixels>, Pixels)> + '_ {
    let layout = &shaped.unwrapped_layout;
    let boundaries = shaped.wrap_boundaries();
    let index_at = |boundary: &gpui::WrapBoundary| {
        layout.runs[boundary.run_ix].glyphs[boundary.glyph_ix].index
    };
    let first_row = boundaries.partition_point(|boundary| index_at(boundary) <= range.start);
    let mut row_start = first_row
        .checked_sub(1)
        .map_or(0, |row| index_at(&boundaries[row]));
    boundaries[first_row..]
        .iter()
        .map(index_at)
        .chain([shaped.len()])
        .enumerate()
        .map_while(move |(row, row_end)| {
            if row_start >= range.end {
                return None;
            }
            let start = range.start.max(row_start);
            let end = range.end.min(row_end);
            let row_x = layout.x_for_index(row_start);
            row_start = row_end;
            let left = layout.x_for_index(start);
            let right = layout.x_for_index(end);
            Some((right > left).then_some((
                point(left - row_x, line_height * (first_row + row)),
                right - left,
            )))
        })
        .flatten()
}
