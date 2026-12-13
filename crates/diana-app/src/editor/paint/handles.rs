use super::*;

/// Draws a task checkbox in the `slot` (the width of its placeholder text) at `origin`: an outlined
/// square, or a filled one with a tick when `checked`.
/// A code block's copy button: a small rounded square with the usual two-sheets icon, or a
/// tick for a moment after the code was copied.
pub(in crate::editor::element) fn paint_lift_card(
    window: &mut Window,
    card: Bounds<Pixels>,
    t: f32,
    palette: &Palette,
) {
    let radii = Corners::all(px(8.0));
    let (near_a, far_a) = if palette.dark {
        (0.24, 0.36)
    } else {
        (0.08, 0.13)
    };
    window.paint_drop_shadows(
        card,
        radii,
        &[
            BoxShadow {
                color: hsla(0.0, 0.0, 0.0, near_a * t),
                offset: point(px(0.0), px(1.0 * t)),
                blur_radius: px(3.0),
                spread_radius: px(0.0),
                inset: false,
            },
            BoxShadow {
                color: hsla(0.0, 0.0, 0.0, far_a * t),
                offset: point(px(0.0), px(6.0 * t)),
                blur_radius: px(16.0),
                spread_radius: px(-4.0),
                inset: false,
            },
        ],
    );
    // Keep the lifted surface opaque (`background` blended toward the lifted tint) so the
    // drop shadow painted underneath never bleeds through the card interior while fading.
    let lift_tint = if palette.dark {
        hsla(0.0, 0.0, 1.0, 0.045 * t)
    } else {
        hsla(0.0, 0.0, 1.0, 0.72 * t)
    };
    let surface = palette.background.blend(lift_tint);
    let border = if palette.dark {
        hsla(0.0, 0.0, 1.0, 0.14 * t)
    } else {
        hsla(0.0, 0.0, 0.0, 0.12 * t)
    };
    window.paint_quad(quad(
        card,
        radii,
        surface,
        Edges::all(px(1.0)),
        border,
        BorderStyle::Solid,
    ));
}

pub(in crate::editor::element) fn paint_handle(
    window: &mut Window,
    center: Point<Pixels>,
    columns: u8,
    rows: u8,
    color: gpui::Hsla,
) {
    for row in 0..rows {
        for column in 0..columns {
            let offset =
                |index, count| px(4.0 * (f32::from(index) - (f32::from(count) - 1.0) / 2.0) - 1.0);
            let mut dot = fill(
                Bounds::new(
                    center + point(offset(column, columns), offset(row, rows)),
                    size(px(2.0), px(2.0)),
                ),
                color,
            );
            dot.corner_radii = Corners::all(px(1.0));
            window.paint_quad(dot);
        }
    }
}

pub(in crate::editor::element) fn ease_out_cubic(t: f32) -> f32 {
    let inv = 1.0 - t.clamp(0.0, 1.0);
    1.0 - inv * inv * inv
}
