use super::*;

/// Paints high-resolution pack images over emoji graphemes whose system glyphs were hidden during
/// shaping.
pub(in crate::editor::element) fn paint_line_emojis(
    window: &mut Window,
    text: &str,
    shaped: &WrappedLine,
    origin: Point<Pixels>,
    line_height: Pixels,
    cx: &gpui::App,
) {
    if text.is_ascii() {
        return;
    }
    let scale = window.scale_factor();
    let mut pos = 0;
    while pos < text.len() {
        let end = diana_core::motion::next_grapheme(text, pos);
        if end <= pos {
            break;
        }
        let g = &text[pos..end];
        if !g.is_ascii()
            && let (Some(a), Some(b)) = (
                shaped.position_for_index(pos, line_height),
                shaped.position_for_index(end, line_height),
            )
            && a.y == b.y
        {
            let advance = (b.x - a.x).max(px(0.0));
            let side = advance.max(line_height * 0.72).min(line_height * 0.92);
            if let Some(img_data) =
                crate::emoji_packs::render_image_for_size(g, f32::from(side), scale, cx)
            {
                let rect = Bounds::new(
                    point(
                        origin.x + a.x + (advance - side) * 0.5,
                        origin.y + a.y + (line_height - side) * 0.5,
                    ),
                    size(side, side),
                );
                window
                    .paint_image(rect, rect, Corners::default(), img_data, 0, false)
                    .ok();
            }
        }
        pos = end;
    }
}
