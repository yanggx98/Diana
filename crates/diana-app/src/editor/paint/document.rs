use super::*;

impl Prepaint {
    #[allow(clippy::type_complexity, clippy::too_many_arguments)]
    pub(in crate::editor::element) fn paint_document(
        &self,
        bounds: Bounds<Pixels>,
        pass: PaintPass<'_>,
        hovered_card: Option<usize>,
        anim: Option<&crate::editor::EditorAnim>,
        loading_pulse: f32,
        diagram_rendering: bool,
        window: &mut Window,
        cx: &mut gpui::App,
    ) {
        let visible = window.content_mask().bounds;
        let layout = pass.layout;
        let metrics = pass.metrics.unwrap_or(self.metrics);
        let palette = pass.palette.unwrap_or(self.palette);
        let (first, end) = if let Some(preview) = pass.preview.filter(|_| pass.floating) {
            (preview.geometry.first, preview.geometry.last + 1)
        } else if let Some(spawn) = pass.spawn.filter(|_| pass.spawn_pass) {
            (spawn.first, spawn.last + 1)
        } else if let Some(delete) = pass.delete.filter(|_| pass.delete_pass) {
            (delete.prev_first, delete.prev_last + 1)
        } else if let Some(settle) = pass.drop_settle.filter(|_| pass.drop_settle_pass) {
            (settle.moved_first, settle.moved_last + 1)
        } else {
            (0, layout.lines.len())
        };
        let visible_lines = (first..end).filter_map(|index| {
            let line = &layout.lines[index];
            let top = bounds.origin.y + line.y + pass.dy(index)?;
            (top + line.height >= visible.top() && top <= visible.bottom())
                .then_some((index, line, top))
        });
        // callout cards (painted before code boxes so nested code blocks sit inside the card)
        let drag_highlight_callout = pass.preview.filter(|_| !pass.floating).and_then(|preview| {
            let target = preview.target?;
            layout
                .drop_indicator(target, bounds.size.width, &metrics, Pixels::ZERO)
                .and_then(|ind| ind.highlight_callout)
        });
        for callout in &layout.callout_boxes {
            let Some(dy_top) = pass.dy(callout.first) else {
                continue;
            };
            let top = bounds.origin.y + callout.top + dy_top;
            let mut bottom = if let Some(fp) = pass.fold.filter(|fp| fp.start == callout.start) {
                bounds.origin.y + fp.cur_bottom + dy_top
            } else if callout.folded {
                bounds.origin.y + callout.bottom + dy_top
            } else if pass
                .lift
                .is_some_and(|l| callout.first < l.first && l.last <= callout.last)
            {
                // Lifting a child block inside this callout leaves the callout frame stationary.
                bounds.origin.y + callout.bottom + dy_top
            } else if let Some((exp_start, _, exp_dy)) = pass.callout_expand
                && exp_start == callout.start
            {
                bounds.origin.y + callout.bottom + dy_top + exp_dy
            } else {
                let dy_bottom = (callout.first..=callout.last)
                    .rev()
                    .find_map(|line_idx| pass.dy(line_idx))
                    .unwrap_or(dy_top);
                bounds.origin.y + callout.bottom + dy_bottom
            };
            if bottom < top + px(1.0) {
                bottom = top + px(1.0);
            }
            let dy = dy_top;
            if bottom < visible.top() || top > visible.bottom() {
                continue;
            }
            let (accent, bg, border) =
                crate::editor::style::callout_colors(callout.color, palette.dark);
            let drop_targeted = drag_highlight_callout == Some(callout.start);
            let card = Bounds::new(
                point(bounds.origin.x, top),
                size(bounds.size.width, (bottom - top).max(px(1.0))),
            );
            let mut box_quad = fill(
                card,
                if drop_targeted {
                    bg.blend(accent.opacity(0.08))
                } else {
                    bg
                },
            );
            box_quad.corner_radii = Corners::all(metrics.callout_radius);
            box_quad.border_widths = Edges::all(if drop_targeted { px(2.0) } else { px(1.0) });
            box_quad.border_color = if drop_targeted { accent } else { border };
            window.paint_quad(box_quad);
            // left accent bar inside the card (pill-rounded with radius <= width/2 so it never
            // spikes past the card's rounded corners)
            let bar_inset = px(4.0);
            let bar_h = (bottom - top - bar_inset * 2.0).max(px(4.0));
            let mut bar = fill(
                Bounds::new(
                    point(bounds.origin.x + px(1.0), top + bar_inset),
                    size(metrics.callout_bar_width, bar_h),
                ),
                accent,
            );
            bar.corner_radii = Corners::all(metrics.callout_bar_width * 0.5);
            window.paint_quad(bar);

            {
                let style = window.text_style();
                let font_size = style.font_size.to_pixels(window.rem_size());
                let header_h = layout.lines[callout.first].line_height.max(px(24.0));
                let header_y = bounds.origin.y + callout.header_top + dy;
                // emoji / icon on the left
                let icon_side = (font_size * 1.15).min(header_h * 0.9);
                if let Some(pack_img) = crate::emoji_packs::render_image_for_size(
                    &callout.icon,
                    f32::from(icon_side),
                    window.scale_factor(),
                    cx,
                ) {
                    let icon_rect = Bounds::new(
                        point(
                            bounds.origin.x + metrics.callout_padding_x,
                            header_y + (header_h - icon_side) * 0.5,
                        ),
                        size(icon_side, icon_side),
                    );
                    window
                        .paint_image(icon_rect, icon_rect, Corners::default(), pack_img, 0, false)
                        .ok();
                } else {
                    let icon_run = TextRun {
                        len: callout.icon.len(),
                        font: style.font(),
                        color: accent,
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    };
                    let shaped_icon = window.text_system().shape_line(
                        SharedString::from(callout.icon.clone()),
                        font_size,
                        &[icon_run],
                        None,
                    );
                    shaped_icon
                        .paint(
                            point(bounds.origin.x + metrics.callout_padding_x, header_y),
                            header_h,
                            TextAlign::Left,
                            None,
                            window,
                            cx,
                        )
                        .ok();
                }
            }
        }
        if let Some(lift) = pass.lift
            && let Some((card, t)) = lift.inner_card
        {
            paint_lift_card(window, card, t, &palette);
        }
        for code_box in &layout.code_boxes {
            if pass
                .fold
                .is_some_and(|fp| code_box.callout_start == Some(fp.start))
            {
                continue;
            }
            let Some(dy) = pass.dy(code_box.first) else {
                continue;
            };
            let (top, bottom) = (
                bounds.origin.y + code_box.top + dy,
                bounds.origin.y + code_box.bottom + dy,
            );
            if bottom < visible.top() || top > visible.bottom() {
                continue;
            }
            let box_x = bounds.origin.x + code_box.left;
            let box_w =
                (bounds.size.width - code_box.left - code_box.right_inset).max(Pixels::ZERO);
            let mut quad = fill(
                Bounds::new(point(box_x, top), size(box_w, bottom - top)),
                palette.code_block_background,
            );
            quad.corner_radii = Corners::all(metrics.code_radius);
            quad.border_widths = Edges::all(px(1.0));
            quad.border_color = palette.code_block_border;
            window.paint_quad(quad);
            if diagram_rendering && layout.lines[code_box.first].diagram_block.is_some() {
                let mut sheen = fill(
                    Bounds::new(point(box_x, top), size(box_w, bottom - top)),
                    palette.caret.opacity(0.02 + 0.04 * loading_pulse),
                );
                sheen.corner_radii = Corners::all(metrics.code_radius);
                window.paint_quad(sheen);
                let mut bar = fill(
                    Bounds::new(
                        point(box_x + metrics.code_radius, top + px(0.5)),
                        size(
                            (box_w - metrics.code_radius * 2.0).max(Pixels::ZERO),
                            px(2.0),
                        ),
                    ),
                    palette.caret.opacity(0.20 + 0.36 * loading_pulse),
                );
                bar.corner_radii = Corners::all(px(1.0));
                window.paint_quad(bar);
            }
            if let Some(label) = &code_box.label {
                // the language, small and quiet in the top left corner
                let style = window.text_style();
                let size = style.font_size.to_pixels(window.rem_size()) * 0.75;
                let run = TextRun {
                    len: label.len(),
                    font: style.font(),
                    color: palette.marker,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                let shaped = window.text_system().shape_line(
                    SharedString::from(label.clone()),
                    size,
                    &[run],
                    None,
                );
                // in line with the code's left edge; balanced top inset matching the bottom padding
                let at = point(
                    box_x + metrics.code_padding_x,
                    top + metrics.code_padding_y * 0.7,
                );
                shaped
                    .paint(at, size * 1.3, TextAlign::Left, None, window, cx)
                    .ok();
            }
        }
        // quote bars and rules
        for (line, top) in visible_lines.clone().map(|(_, line, top)| (line, top)) {
            if line.callout_folded {
                continue;
            }
            let quote_base = if line
                .display
                .as_ref()
                .and_then(|d| d.block.callout.as_ref())
                .is_some()
            {
                metrics.callout_padding_x
            } else {
                Pixels::ZERO
            };
            for depth in 0..line.quote {
                let x = bounds.origin.x
                    + quote_base
                    + metrics.quote_indent * f32::from(depth)
                    + metrics.quote_indent * 0.25;
                let bar_height = (line.height - line.pad_top - line.pad_bottom).max(Pixels::ZERO);
                window.paint_quad(fill(
                    Bounds::new(
                        point(x, top + line.pad_top),
                        size(metrics.quote_bar_width, bar_height),
                    ),
                    palette.quote_bar,
                ));
            }
            if line.rule {
                let y = top + line.pad_top + (line.line_height - metrics.rule_thickness) * 0.5;
                window.paint_quad(fill(
                    Bounds::new(
                        point(bounds.origin.x + line.x, y),
                        size(line.wrap_width, metrics.rule_thickness),
                    ),
                    palette.rule,
                ));
            }
        }
        // Paint each visible cell at its column's translated position.
        for (index, line, top) in visible_lines.clone() {
            if line.callout_folded {
                continue;
            }
            let Some(table) = &line.table else { continue };
            if table.delimiter {
                continue;
            }
            let top = top + line.table_handle_band;
            let row_height = line.height - line.table_handle_band;
            let first_row = table.header || index == 0 || layout.lines[index - 1].table.is_none();
            let mut left = bounds.origin.x + table.left;
            for (column, &width) in table.columns.iter().enumerate() {
                let x = left;
                left += width;
                let Some(dx) = pass.dx(index, column) else {
                    continue;
                };
                let x = x + dx;
                if table.header {
                    window.paint_quad(fill(
                        Bounds::new(point(x, top), size(width, row_height)),
                        palette.table_header_background,
                    ));
                }
                let border = |window: &mut Window, x, y, width, height| {
                    window.paint_quad(fill(
                        Bounds::new(point(x, y), size(width, height)),
                        palette.table_border,
                    ));
                };
                if first_row || pass.floating {
                    border(window, x, top, width, px(1.0));
                }
                border(window, x, top + row_height - px(1.0), width, px(1.0));
                border(window, x, top, px(1.0), row_height);
                if column + 1 == table.columns.len() || pass.floating {
                    border(window, x + width - px(1.0), top, px(1.0), row_height);
                }
                if let Some(cell) = line.cells.get(column) {
                    let cell_origin = point(
                        bounds.origin.x + cell.x + dx,
                        top + line.pad_top - line.table_handle_band,
                    );
                    paint_line_inline_code(
                        window,
                        &cell.display,
                        &cell.shaped,
                        cell_origin,
                        line.line_height,
                        &self.palette,
                    );
                    paint_line_highlights(
                        window,
                        &cell.display,
                        &cell.shaped,
                        cell_origin,
                        line.line_height,
                        cell.width,
                        &self.palette,
                    );
                    cell.shaped
                        .paint(
                            cell_origin,
                            line.line_height,
                            TextAlign::Left,
                            None,
                            window,
                            cx,
                        )
                        .ok();
                    if crate::emoji_packs::active_id(cx).is_some() {
                        paint_line_emojis(
                            window,
                            &cell.display.text,
                            &cell.shaped,
                            cell_origin,
                            line.line_height,
                            cx,
                        );
                    }
                }
            }
        }
        // Custom `==highlight==` backgrounds/strokes behind selection, search matches, and text.
        for (_, line, top) in visible_lines.clone() {
            if line.callout_folded || line.table.is_some() {
                continue;
            }
            if let (Some(display), Some(shaped)) = (&line.display, &line.shaped) {
                let text_origin = point(bounds.origin.x + line.x, top + line.pad_top);
                paint_line_inline_code(
                    window,
                    display,
                    shaped,
                    text_origin,
                    line.line_height,
                    &self.palette,
                );
                paint_line_highlights(
                    window,
                    display,
                    shaped,
                    text_origin,
                    line.line_height,
                    line.wrap_width,
                    &self.palette,
                );
            }
        }
        for quad in self.search_matches.iter().chain(&self.selection) {
            if let Some(quad) = pass.highlight(quad, bounds.origin)
                && quad.bounds.bottom() >= visible.top()
                && quad.bounds.top() <= visible.bottom()
            {
                window.paint_quad(quad);
            }
        }
        // Pictures and inline diagrams.
        for (index, line, top) in visible_lines.clone() {
            if line.callout_folded {
                continue;
            }
            if let Some(slot) = &line.image {
                let top = top + line.pad_top;
                let image_bounds = Bounds::new(
                    point(
                        bounds.origin.x + line.x + px(crate::editor::image::INSET),
                        top,
                    ),
                    size(slot.width, slot.height),
                );
                let canvas_card = line.diagram_start.is_none() && slot.editable_canvas;
                let framed_picture = line.diagram_start.is_none() && !slot.transparent_svg;
                let radii = Corners::all(px(if canvas_card {
                    8.0
                } else if framed_picture {
                    4.0
                } else {
                    0.0
                }));
                if canvas_card {
                    use crate::editor::CanvasFrameStyle;
                    let frame_style = palette.canvas_frame_style;
                    if matches!(
                        frame_style,
                        CanvasFrameStyle::Card | CanvasFrameStyle::DottedCard
                    ) {
                        window.paint_drop_shadows(
                            image_bounds,
                            radii,
                            &[BoxShadow {
                                color: hsla(0.0, 0.0, 0.0, if palette.dark { 0.34 } else { 0.09 }),
                                offset: point(px(0.0), px(2.0)),
                                blur_radius: px(6.0),
                                spread_radius: px(0.0),
                                inset: false,
                            }],
                        );
                    }
                    // Paint an opaque surface before the transparent SVG so outer drop shadows
                    // never bleed through the drawing interior.
                    let surface_bg = match frame_style {
                        CanvasFrameStyle::Tint => {
                            palette.background.blend(palette.code_block_background)
                        }
                        CanvasFrameStyle::Card
                        | CanvasFrameStyle::DottedCard
                        | CanvasFrameStyle::DottedFlat => palette.canvas_card_background,
                    };
                    let mut surface_quad = fill(image_bounds, surface_bg);
                    surface_quad.corner_radii = radii;
                    window.paint_quad(surface_quad);

                    if matches!(
                        frame_style,
                        CanvasFrameStyle::DottedCard | CanvasFrameStyle::DottedFlat
                    ) {
                        let step = 16.0_f32;
                        let inset = 10.0_f32;
                        let inner_w = (f32::from(image_bounds.size.width) - inset * 2.0).max(0.0);
                        let inner_h = (f32::from(image_bounds.size.height) - inset * 2.0).max(0.0);
                        let cols = (inner_w / step).floor() as usize + 1;
                        let rows = (inner_h / step).floor() as usize + 1;
                        if inner_w > 0.0 && inner_h > 0.0 && cols.saturating_mul(rows) <= 4_000 {
                            let dot_r = 1.0_f32;
                            let dot_d = px(dot_r * 2.0);
                            let dot_color = palette.canvas_dot_color;
                            for r in 0..rows {
                                let y = image_bounds.origin.y + px(inset + r as f32 * step);
                                for c in 0..cols {
                                    let x = image_bounds.origin.x + px(inset + c as f32 * step);
                                    let mut dot = fill(
                                        Bounds::new(
                                            point(x - px(dot_r), y - px(dot_r)),
                                            size(dot_d, dot_d),
                                        ),
                                        dot_color,
                                    );
                                    dot.corner_radii = Corners::all(px(dot_r));
                                    window.paint_quad(dot);
                                }
                            }
                        }
                    }
                } else if framed_picture {
                    // a soft shadow under the picture, the picture, then a thin line over its
                    // edge (a picture with a white background would otherwise melt into the page)
                    window.paint_drop_shadows(
                        image_bounds,
                        radii,
                        &[BoxShadow {
                            color: hsla(0.0, 0.0, 0.0, 0.16),
                            offset: point(px(0.0), px(1.0)),
                            blur_radius: px(4.0),
                            spread_radius: px(0.0),
                            inset: false,
                        }],
                    );
                }
                window
                    .paint_image(
                        image_bounds,
                        image_bounds,
                        radii,
                        slot.data.clone(),
                        0,
                        false,
                    )
                    .ok();
                if canvas_card || framed_picture {
                    window.paint_quad(quad(
                        image_bounds,
                        radii,
                        hsla(0.0, 0.0, 0.0, 0.0),
                        Edges::all(px(1.0)),
                        palette.image_border,
                        BorderStyle::Solid,
                    ));
                }
                // the caret is on this picture: a ring around it says it is selected
                if self.picture == Some(index) {
                    window.paint_quad(quad(
                        Bounds::new(
                            image_bounds.origin - point(px(3.0), px(3.0)),
                            image_bounds.size + size(px(6.0), px(6.0)),
                        ),
                        px(7.0),
                        hsla(0.0, 0.0, 0.0, 0.0),
                        Edges::all(px(2.0)),
                        self.palette.caret,
                        BorderStyle::Solid,
                    ));
                }
            }
            // Live diagram/math preview rendered directly below its editable source in `Both` mode.
            if let Some(slot) = &line.diagram_preview {
                let preview_top = top + line.height - slot.height - metrics.image_padding;
                let preview_bounds = Bounds::new(
                    point(
                        bounds.origin.x + px(crate::editor::image::INSET),
                        preview_top,
                    ),
                    size(slot.width, slot.height),
                );
                window
                    .paint_image(
                        preview_bounds,
                        preview_bounds,
                        Corners::all(px(0.0)),
                        slot.data.clone(),
                        0,
                        false,
                    )
                    .ok();
            }
        }
        // Rendered link cards (` ```card ` fenced blocks).
        {
            let text_color = window.text_style().color;
            for cbox in &layout.card_boxes {
                let Some(dy) = pass.dy(cbox.line) else {
                    continue;
                };
                let rect = Bounds::new(
                    point(
                        bounds.origin.x + cbox.rect.origin.x,
                        bounds.origin.y + cbox.rect.origin.y + dy,
                    ),
                    cbox.rect.size,
                );
                if rect.bottom() < visible.top() || rect.top() > visible.bottom() {
                    continue;
                }
                if let Some(slot) = &layout.lines[cbox.line].card {
                    let selected = self.selected_card == Some(cbox.start);
                    let is_hovered = pass.preview.is_none() && hovered_card == Some(cbox.start);
                    crate::editor::card_paint::paint_card(
                        window,
                        rect,
                        slot,
                        selected,
                        is_hovered,
                        loading_pulse,
                        &self.font,
                        &self.mono_font,
                        &self.palette,
                        text_color,
                        cx,
                    );
                }
            }
        }
        paint_list_guides(
            layout,
            bounds.origin,
            &metrics,
            &palette,
            |line| pass.dy(line),
            window,
        );
        // text and list gutters
        for (line_index, line, top) in visible_lines {
            if line.callout_folded {
                continue;
            }
            let top = top + line.pad_top;
            if let Some(shaped) = &line.shaped {
                let at = point(bounds.origin.x + line.x, top);
                shaped
                    .paint(at, line.line_height, TextAlign::Left, None, window, cx)
                    .ok();
                let is_code_line = line
                    .display
                    .as_ref()
                    .is_some_and(|d| d.block.code != diana_core::display::CodeLine::None);
                if !is_code_line && crate::emoji_packs::active_id(cx).is_some() {
                    let line_text = line
                        .display
                        .as_ref()
                        .map(|d| d.text.as_str())
                        .unwrap_or_else(|| {
                            self.doc_text
                                .get(line.start..line.start + line.len)
                                .unwrap_or("")
                        });
                    paint_line_emojis(window, line_text, shaped, at, line.line_height, cx);
                }
            }
            paint_list_marker(
                line,
                point(bounds.origin.x, top),
                &metrics,
                &palette,
                window,
                cx,
            );
            if let (Some(shaped), Some(display)) = (&line.shaped, &line.display) {
                for run in display.runs.iter().filter(|r| r.style.checkbox.is_some()) {
                    let (Some(a), Some(b)) = (
                        shaped.position_for_index(run.range.start, line.line_height),
                        shaped.position_for_index(run.range.end, line.line_height),
                    ) else {
                        continue;
                    };
                    let checked = run.style.checkbox == Some(true);
                    let progress = anim.map_or(if checked { 1.0 } else { 0.0 }, |a| {
                        a.checkbox_progress(line_index, checked)
                    });
                    paint_checkbox(
                        window,
                        point(bounds.origin.x + line.x + a.x, top + a.y),
                        b.x - a.x,
                        line.line_height,
                        progress,
                        &self.palette,
                    );
                }
            }
        }
    }
}
