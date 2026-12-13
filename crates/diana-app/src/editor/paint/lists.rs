use super::*;

/// Draws a two-segment checkmark `p0 -> p1 -> p2` progressively according to `progress` (`0..=1`).
fn paint_checkmark_stroke(
    window: &mut Window,
    p0: Point<Pixels>,
    p1: Point<Pixels>,
    p2: Point<Pixels>,
    progress: f32,
    stroke: Pixels,
    color: gpui::Hsla,
) {
    let t = progress.clamp(0.0, 1.0);
    if t <= 0.01 {
        return;
    }
    let lerp_pt = |a: Point<Pixels>, b: Point<Pixels>, f: f32| {
        point(a.x + (b.x - a.x) * f, a.y + (b.y - a.y) * f)
    };
    let split = 0.35_f32;
    let mut tick = PathBuilder::stroke(stroke);
    tick.move_to(p0);
    if t <= split {
        tick.line_to(lerp_pt(p0, p1, t / split));
    } else {
        tick.line_to(p1);
        tick.line_to(lerp_pt(p1, p2, (t - split) / (1.0 - split)));
    }
    if let Ok(path) = tick.build() {
        window.paint_path(path, color);
    }
}

fn diamond_radius(indent: u8, em: Pixels) -> Pixels {
    em * if indent <= 2 { 0.32 } else { 0.21 }
}

pub(crate) fn paint_list_diamond(
    center: Point<Pixels>,
    indent: u8,
    em: Pixels,
    color: gpui::Hsla,
    window: &mut Window,
) {
    let hollow = indent == 2;
    let radius = diamond_radius(indent, em) - if hollow { px(0.5) } else { Pixels::ZERO };
    let mut diamond = if hollow {
        PathBuilder::stroke(px(1.0))
    } else {
        PathBuilder::fill()
    };
    diamond.move_to(point(center.x, center.y - radius));
    diamond.line_to(point(center.x + radius, center.y));
    diamond.line_to(point(center.x, center.y + radius));
    diamond.line_to(point(center.x - radius, center.y));
    diamond.close();
    if let Ok(path) = diamond.build() {
        window.paint_path(path, color);
    }
}

pub(in crate::editor::element) fn paint_list_marker(
    line: &LineLayout,
    origin: Point<Pixels>,
    metrics: &BlockMetrics,
    palette: &Palette,
    window: &mut Window,
    cx: &mut gpui::App,
) {
    if metrics.list_style != ListStyle::Classic
        && let Some(indent) = line.diamond_indent()
        && line.shaped.is_some()
    {
        paint_list_diamond(
            point(
                origin.x + line.x - metrics.gutter_width * 0.4,
                origin.y + line.line_height * 0.5,
            ),
            indent,
            metrics.gutter_width * 0.5,
            palette.marker,
            window,
        );
    } else if let Some(gutter) = &line.gutter {
        let x = origin.x + line.x - gutter.width() - metrics.gutter_width * 0.2;
        gutter
            .paint(
                point(x, origin.y),
                line.line_height,
                TextAlign::Left,
                None,
                window,
                cx,
            )
            .ok();
    }
}

pub(in crate::editor::element) fn paint_list_guides(
    layout: &EditorLayout,
    origin: Point<Pixels>,
    metrics: &BlockMetrics,
    palette: &Palette,
    dy: impl Fn(usize) -> Option<Pixels>,
    window: &mut Window,
) {
    let visible = window.content_mask().bounds;
    let em = metrics.gutter_width * 0.5;
    for guide in &layout.list_guides {
        let (Some(first_dy), Some(last_dy)) = (dy(guide.first), dy(guide.last)) else {
            continue;
        };
        let first = &layout.lines[guide.first];
        let last = &layout.lines[guide.last];
        let Some(indent) = first.diamond_indent() else {
            continue;
        };
        let radius = diamond_radius(indent, em);
        let top =
            (origin.y + first.y + first_dy + first.pad_top + first.line_height * 0.5 + radius)
                .max(visible.top());
        let end = if guide.ends_at_marker {
            last.pad_top + last.line_height * 0.5 - radius
        } else {
            last.height - last.pad_bottom
        };
        let bottom = (origin.y + last.y + last_dy + end).min(visible.bottom());
        if bottom > top {
            let x = origin.x + first.x - metrics.gutter_width * 0.4;
            window.paint_quad(fill(
                Bounds::new(point(x - px(0.5), top), size(px(1.0), bottom - top)),
                palette.marker.opacity(0.4),
            ));
        }
    }
}

pub(in crate::editor::element) fn paint_checkbox(
    window: &mut Window,
    origin: Point<Pixels>,
    slot: Pixels,
    line_height: Pixels,
    progress: f32,
    palette: &Palette,
) {
    let side = (line_height * 0.62).min(slot.max(px(12.0)));
    let top_left = point(
        origin.x + (slot - side) * 0.5,
        origin.y + (line_height - side) * 0.5,
    );
    let bounds = Bounds::new(top_left, size(side, side));
    let transparent = hsla(0.0, 0.0, 0.0, 0.0);
    let e = ease_out_cubic(progress);
    if e < 0.99 {
        window.paint_quad(quad(
            bounds,
            px(3.0),
            transparent,
            Edges::all(px(1.5)),
            palette.marker.opacity(1.0 - e),
            BorderStyle::Solid,
        ));
    }
    if e > 0.01 {
        window.paint_quad(quad(
            bounds,
            px(3.0),
            palette.checkbox.opacity(e),
            Edges::all(Pixels::ZERO),
            transparent,
            BorderStyle::Solid,
        ));
        let tick_t = ((e - 0.15) / 0.85).clamp(0.0, 1.0);
        let at = |fx: f32, fy: f32| point(top_left.x + side * fx, top_left.y + side * fy);
        paint_checkmark_stroke(
            window,
            at(0.24, 0.52),
            at(0.43, 0.70),
            at(0.76, 0.32),
            tick_t,
            px(1.8),
            palette.checkbox_check.opacity(e),
        );
    }
}
