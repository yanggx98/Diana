use super::*;

/// The editor's colors from the app theme. This is the only place the editor meets the UI
/// component library's theme.
pub(crate) fn editor_palette(cx: &App) -> Palette {
    let t = cx.theme();
    // a code block is a faint veil of the text color over the page, so it shows on any theme
    let veil = if t.is_dark() { 0.07 } else { 0.045 };
    let canvas_card_background = if t.is_dark() {
        t.background.blend(t.foreground.opacity(0.035))
    } else {
        t.background
    };
    let canvas_dot_color = t.foreground.opacity(if t.is_dark() { 0.11 } else { 0.09 });
    Palette {
        dark: t.is_dark(),
        background: t.background,
        block_control_background: t.background,
        highlight_style: crate::settings::highlight_style(cx),
        highlight_color: crate::settings::highlight_color(cx),
        card_style: crate::settings::card_style(cx),
        canvas_frame_style: crate::settings::canvas_frame_style(cx),
        canvas_stroke_feel: crate::settings::canvas_stroke_feel(cx),
        canvas_stroke_brush: crate::settings::canvas_stroke_brush(cx),
        canvas_card_background,
        canvas_dot_color,
        link: t.link,
        code_background: t.muted,
        marker: t.muted_foreground,
        caret: t.primary,
        handle: t.muted_foreground,
        drag_background: t.background.opacity(0.94),
        drag_shadow: gpui::black().opacity(0.22),
        handle_hover: t.foreground,
        selection: t.selection,
        search_match: t.yellow.opacity(0.28),
        search_active_match: t.yellow.opacity(0.58),
        quote_bar: t.border,
        code_block_background: t.foreground.opacity(veil),
        code_block_border: t.border,
        // the theme's link color is its (near black) primary, which would not set a tag apart
        tag: t.blue,
        tag_background: t.blue.opacity(0.12),
        rule: t.border,
        table_border: t.border,
        table_header_background: t.muted,
        image_border: t.border,
        image_placeholder: t.muted_foreground,
        checkbox: t.primary,
        checkbox_check: t.primary_foreground,
        // replaced by the code theme just below
        ..Palette::default()
    }
    .with_syntax(t.is_dark())
}
