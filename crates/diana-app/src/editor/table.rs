//! Table geometry: column widths, where text sits in a cell, which column a point is in.

use diana_core::markdown::Align;
use gpui::Pixels;

/// Tables with more rows than this are shown as plain source (laying out a table shapes every
/// cell of it).
pub const MAX_TABLE_ROWS: usize = 200;

/// The width of each column: its widest cell plus padding on both sides. `rows` holds the
/// width of every cell of every row; short rows leave their missing cells out and extra cells
/// widen extra columns, so rows with different numbers of cells still line up.
pub fn column_widths(rows: &[Vec<Pixels>], padding: Pixels) -> Vec<Pixels> {
    let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
    (0..columns)
        .map(|c| {
            let widest = rows
                .iter()
                .filter_map(|row| row.get(c))
                .fold(Pixels::ZERO, |a, &w| a.max(w));
            widest + padding * 2.0
        })
        .collect()
}

/// Scales `columns` to match `available` width: expands proportionally when narrower, and shrinks
/// proportionally when wider (while keeping each column at least `padding * 2 + 16px` if possible).
pub fn fit_columns(mut columns: Vec<Pixels>, available: Pixels, padding: Pixels) -> Vec<Pixels> {
    let natural = columns.iter().fold(Pixels::ZERO, |a, w| a + *w);
    if natural <= Pixels::ZERO || available <= Pixels::ZERO {
        return columns;
    }
    if natural < available {
        let scale = f32::from(available) / f32::from(natural);
        for w in &mut columns {
            *w *= scale;
        }
        return columns;
    }
    if natural > available {
        let min_col = (padding * 2.0 + gpui::px(16.0)).min(available / columns.len() as f32);
        let floor_sum = min_col * columns.len() as f32;
        let spare_avail = (available - floor_sum).max(Pixels::ZERO);
        let spare_nat: Pixels = columns
            .iter()
            .map(|&w| (w - min_col).max(Pixels::ZERO))
            .fold(Pixels::ZERO, |a, w| a + w);
        if spare_nat > Pixels::ZERO {
            let scale = f32::from(spare_avail) / f32::from(spare_nat);
            for w in &mut columns {
                *w = min_col + (*w - min_col).max(Pixels::ZERO) * scale;
            }
        } else {
            let equal = available / columns.len() as f32;
            columns.fill(equal);
        }
    }
    columns
}

/// Left edge of a cell's text inside its column.
pub fn text_x(
    align: Align,
    column_start: Pixels,
    column_width: Pixels,
    cell_width: Pixels,
    padding: Pixels,
) -> Pixels {
    match align {
        Align::Left => column_start + padding,
        Align::Center => column_start + (column_width - cell_width) * 0.5,
        Align::Right => column_start + column_width - padding - cell_width,
    }
}

/// The column that contains `x` (columns follow each other from `x = 0`), or the nearest one.
pub fn column_at(widths: &[Pixels], x: Pixels) -> usize {
    let mut start = Pixels::ZERO;
    for (i, &w) in widths.iter().enumerate() {
        if x < start + w {
            return i;
        }
        start += w;
    }
    widths.len().saturating_sub(1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::px;

    #[test]
    fn column_widths_use_the_widest_cell_plus_padding() {
        let rows = vec![vec![px(10.0), px(20.0)], vec![px(30.0), px(5.0)]];
        assert_eq!(column_widths(&rows, px(2.0)), [px(34.0), px(24.0)]);
    }

    #[test]
    fn ragged_rows_still_align() {
        // a short row leaves its missing cells out; an extra cell widens an extra column
        let rows = vec![vec![px(1.0)], vec![px(1.0), px(5.0)], vec![]];
        assert_eq!(column_widths(&rows, px(1.0)), [px(3.0), px(7.0)]);
        assert!(column_widths(&[], px(1.0)).is_empty());
        assert_eq!(
            column_widths(&[vec![]], px(1.0)),
            Vec::<gpui::Pixels>::new()
        );
    }

    #[test]
    fn text_x_follows_the_alignment() {
        use diana_core::markdown::Align::*;
        let (start, width, cell, pad) = (px(100.0), px(80.0), px(30.0), px(8.0));
        assert_eq!(text_x(Left, start, width, cell, pad), px(108.0));
        assert_eq!(text_x(Center, start, width, cell, pad), px(125.0));
        assert_eq!(text_x(Right, start, width, cell, pad), px(142.0));
    }

    #[test]
    fn column_at_finds_the_column_or_the_nearest() {
        let widths = [px(50.0), px(30.0), px(20.0)];
        assert_eq!(column_at(&widths, px(10.0)), 0);
        assert_eq!(column_at(&widths, px(50.0)), 1);
        assert_eq!(column_at(&widths, px(79.0)), 1);
        assert_eq!(column_at(&widths, px(80.0)), 2);
        assert_eq!(column_at(&widths, px(-5.0)), 0);
        assert_eq!(column_at(&widths, px(500.0)), 2);
        assert_eq!(column_at(&[], px(5.0)), 0);
    }
}
