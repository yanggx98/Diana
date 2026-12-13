use super::*;

/// Paints custom `==highlight==` decorations behind one shaped line (or table cell).
/// Styles `Flat` and `Wavy` are rendered natively via `TextRun` and skipped here.
pub(in crate::editor::element) fn paint_line_highlights(
    window: &mut Window,
    display: &LineDisplay,
    shaped: &WrappedLine,
    origin: Point<Pixels>,
    line_height: Pixels,
    wrap_width: Pixels,
    palette: &Palette,
) {
    if matches!(
        palette.highlight_style,
        HighlightStyle::Flat | HighlightStyle::Wavy
    ) {
        return;
    }
    let mut ranges: Vec<std::ops::Range<usize>> = Vec::new();
    for run in &display.runs {
        let active = run.style.highlight
            && !run.style.marker
            && !run.style.block_code
            && !run.style.front_matter;
        if !active || run.range.is_empty() {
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
    paint_highlight_ranges(
        window,
        &ranges,
        shaped,
        origin,
        line_height,
        wrap_width,
        palette,
    );
}

pub(in crate::editor::element) fn paint_highlight_ranges(
    window: &mut Window,
    ranges: &[Range<usize>],
    shaped: &WrappedLine,
    origin: Point<Pixels>,
    line_height: Pixels,
    wrap_width: Pixels,
    palette: &Palette,
) {
    if matches!(
        palette.highlight_style,
        HighlightStyle::Flat | HighlightStyle::Wavy
    ) || ranges.is_empty()
    {
        return;
    }
    let lh = line_height;
    let lh_f = f32::from(lh).max(1.0);
    for range in ranges {
        let Some(p0) = shaped.position_for_index(range.start, lh) else {
            continue;
        };
        let Some(p1) = shaped.position_for_index(range.end, lh) else {
            continue;
        };
        if (p0.y - p1.y).abs() < px(0.5) {
            let w = (p1.x - p0.x).max(px(2.0));
            let rect = Bounds::new(origin + p0, size(w, lh));
            paint_highlight_segment(window, rect, palette);
        } else {
            let rows = ((f32::from(p1.y - p0.y) / lh_f).round() as usize) + 1;
            let row_right = wrap_width.max(p0.x + px(2.0));
            for row in 0..rows {
                let y = origin.y + p0.y + lh * row as f32;
                let left = if row == 0 { origin.x + p0.x } else { origin.x };
                let right = if row + 1 == rows {
                    origin.x + p1.x
                } else {
                    origin.x + row_right
                };
                if right > left + px(1.0) {
                    let rect = Bounds::new(point(left, y), size(right - left, lh));
                    paint_highlight_segment(window, rect, palette);
                }
            }
        }
    }
}

pub(in crate::editor::element) fn paint_highlight_segment(
    window: &mut Window,
    rect: Bounds<Pixels>,
    palette: &Palette,
) {
    let tones = palette.highlight_color.tones(palette.dark);
    let x = f32::from(rect.origin.x);
    let y = f32::from(rect.origin.y);
    let w = f32::from(rect.size.width);
    let h = f32::from(rect.size.height);
    let accent = hsla(
        tones.strong.h,
        tones.strong.s,
        tones.strong.l,
        if palette.dark { 0.76 } else { 0.72 },
    );

    match palette.highlight_style {
        HighlightStyle::Flat | HighlightStyle::Wavy => {}
        HighlightStyle::Pill => {
            let b = Bounds::new(
                point(px(x - 2.0), px(y + h * 0.08)),
                size(px(w + 4.0), px(h * 0.84)),
            );
            window.paint_quad(fill(b, tones.mid_bg).corner_radii(Corners::all(px(4.0))));
        }
        HighlightStyle::HalfStroke => {
            let b = Bounds::new(
                point(px(x - 1.5), px(y + h * 0.54)),
                size(px(w + 3.0), px(h * 0.36)),
            );
            window.paint_quad(fill(b, tones.strong).corner_radii(Corners::all(px(2.5))));
        }
        HighlightStyle::TintUnderline => {
            let top = Bounds::new(
                point(px(x - 2.0), px(y + h * 0.08)),
                size(px(w + 4.0), px(h * 0.82)),
            );
            window.paint_quad(fill(top, tones.soft_bg).corner_radii(Corners {
                top_left: px(3.0),
                top_right: px(3.0),
                bottom_left: px(1.0),
                bottom_right: px(1.0),
            }));
            let bar = Bounds::new(
                point(px(x - 2.0), px(y + h * 0.86)),
                size(px(w + 4.0), px(2.0)),
            );
            window.paint_quad(fill(bar, accent).corner_radii(Corners::all(px(1.0))));
        }
        HighlightStyle::Underline => {
            let bar = Bounds::new(
                point(px(x - 1.0), px(y + h * 0.84)),
                size(px(w + 2.0), px(2.5)),
            );
            window.paint_quad(fill(bar, accent).corner_radii(Corners::all(px(1.25))));
        }
        HighlightStyle::Badge => {
            let b = Bounds::new(
                point(px(x - 2.5), px(y + h * 0.08)),
                size(px(w + 5.0), px(h * 0.84)),
            );
            window.paint_quad(fill(b, tones.soft_bg).corner_radii(Corners::all(px(4.0))));
        }
        HighlightStyle::DualStroke => {
            let wash = Bounds::new(
                point(px(x - 2.0), px(y + h * 0.12)),
                size(px(w + 4.0), px(h * 0.78)),
            );
            window.paint_quad(fill(wash, tones.soft_bg).corner_radii(Corners::all(px(3.0))));
            let band = Bounds::new(
                point(px(x - 2.0), px(y + h * 0.56)),
                size(px(w + 4.0), px(h * 0.34)),
            );
            window.paint_quad(fill(band, tones.strong).corner_radii(Corners {
                top_left: px(1.5),
                top_right: px(1.5),
                bottom_left: px(3.0),
                bottom_right: px(3.0),
            }));
        }
        HighlightStyle::SketchBrush => {
            let pt = |fx: f32, fy: f32| point(px(x - 2.0 + (w + 4.0) * fx), px(y + h * fy));
            // Softer upper brush pass
            let mut soft = PathBuilder::fill();
            soft.move_to(pt(0.01, 0.36));
            soft.curve_to(pt(0.99, 0.28), pt(0.50, 0.26));
            soft.line_to(pt(0.98, 0.64));
            soft.curve_to(pt(0.02, 0.70), pt(0.50, 0.68));
            soft.close();
            if let Ok(path) = soft.build() {
                window.paint_path(path, tones.soft_bg);
            }
            // Stronger lower chisel-tip marker stroke
            let mut bold = PathBuilder::fill();
            bold.move_to(pt(0.02, 0.64));
            bold.curve_to(pt(0.98, 0.52), pt(0.48, 0.58));
            bold.line_to(pt(1.00, 0.84));
            bold.curve_to(pt(0.00, 0.90), pt(0.52, 0.89));
            bold.close();
            if let Ok(path) = bold.build() {
                window.paint_path(path, tones.strong);
            }
        }
        HighlightStyle::SketchDouble => {
            let pt = |fx: f32, fy: f32| point(px(x - 1.5 + (w + 3.0) * fx), px(y + h * fy));
            let mut line1 = PathBuilder::stroke(px(2.0));
            line1.move_to(pt(0.00, 0.86));
            line1.curve_to(pt(1.00, 0.82), pt(0.48, 0.80));
            if let Ok(path) = line1.build() {
                window.paint_path(path, accent);
            }
            let soft_stroke = hsla(
                tones.strong.h,
                tones.strong.s,
                tones.strong.l,
                if palette.dark { 0.45 } else { 0.42 },
            );
            let mut line2 = PathBuilder::stroke(px(1.4));
            line2.move_to(pt(0.03, 0.95));
            line2.curve_to(pt(0.97, 0.92), pt(0.54, 0.98));
            if let Ok(path) = line2.build() {
                window.paint_path(path, soft_stroke);
            }
        }
        HighlightStyle::SketchCircle => {
            let pad_x = 4.5_f32;
            let l = x - pad_x;
            let r = x + w + pad_x;
            let t = y + h * 0.08;
            let b = y + h * 0.94;
            let mid_x = (l + r) * 0.5;
            let mid_y = (t + b) * 0.5;
            let mut loop_path = PathBuilder::stroke(px(1.7));
            loop_path.move_to(point(px(l + (r - l) * 0.08), px(t + 1.5)));
            // Top arch
            loop_path.curve_to(
                point(px(r - 2.0), px(t + 3.0)),
                point(px(mid_x), px(t - 2.5)),
            );
            // Right curve
            loop_path.curve_to(
                point(px(r - 3.0), px(b - 1.5)),
                point(px(r + 3.0), px(mid_y)),
            );
            // Bottom arch
            loop_path.curve_to(
                point(px(l + 3.0), px(b - 2.0)),
                point(px(mid_x), px(b + 2.5)),
            );
            // Left curve + slight organic overshoot at the top-left
            loop_path.curve_to(
                point(px(l + 2.5), px(t + 2.5)),
                point(px(l - 3.0), px(mid_y)),
            );
            loop_path.curve_to(
                point(px(l + (r - l) * 0.30), px(t + 0.5)),
                point(px(l + (r - l) * 0.16), px(t - 1.5)),
            );
            if let Ok(path) = loop_path.build() {
                window.paint_path(path, accent);
            }
        }
    }
}
