use super::*;

impl Prepaint {
    #[allow(clippy::too_many_arguments)]
    pub(in crate::editor::element) fn paint_callout_body_lines(
        &self,
        layout: &EditorLayout,
        lines: std::ops::RangeInclusive<usize>,
        bounds: Bounds<Pixels>,
        dy: Pixels,
        anim: Option<&crate::editor::EditorAnim>,
        window: &mut Window,
        cx: &mut gpui::App,
    ) {
        let visible = window.content_mask().bounds;
        let metrics = self.metrics;
        let first_idx = *lines.start();
        let last_idx = *lines.end();
        for code_box in &layout.code_boxes {
            if code_box.last < first_idx || code_box.first > last_idx {
                continue;
            }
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
            let mut box_quad = fill(
                Bounds::new(point(box_x, top), size(box_w, bottom - top)),
                self.palette.code_block_background,
            );
            box_quad.corner_radii = Corners::all(metrics.code_radius);
            box_quad.border_widths = Edges::all(px(1.0));
            box_quad.border_color = self.palette.code_block_border;
            window.paint_quad(box_quad);
        }
        paint_list_guides(
            layout,
            bounds.origin,
            &metrics,
            &self.palette,
            |line| lines.contains(&line).then_some(dy),
            window,
        );
        for index in lines {
            let Some(line) = layout.lines.get(index) else {
                break;
            };
            if line.callout_folded {
                continue;
            }
            let top = bounds.origin.y + line.y + dy;
            if top + line.height < visible.top() || top > visible.bottom() {
                continue;
            }
            for depth in 0..line.quote {
                let x = bounds.origin.x
                    + metrics.callout_padding_x
                    + metrics.quote_indent * f32::from(depth)
                    + metrics.quote_indent * 0.25;
                let bar_height = (line.height - line.pad_top - line.pad_bottom).max(Pixels::ZERO);
                window.paint_quad(fill(
                    Bounds::new(
                        point(x, top + line.pad_top),
                        size(metrics.quote_bar_width, bar_height),
                    ),
                    self.palette.quote_bar,
                ));
            }
            if line.rule {
                let y = top + line.pad_top + (line.line_height - metrics.rule_thickness) * 0.5;
                window.paint_quad(fill(
                    Bounds::new(
                        point(bounds.origin.x + line.x, y),
                        size(line.wrap_width, metrics.rule_thickness),
                    ),
                    self.palette.rule,
                ));
            }
            if let Some(table) = &line.table
                && !table.delimiter
            {
                let row_top = top + line.table_handle_band;
                let row_height = line.height - line.table_handle_band;
                let first_row =
                    table.header || index == 0 || layout.lines[index - 1].table.is_none();
                let mut left = bounds.origin.x + table.left;
                for (column, &width) in table.columns.iter().enumerate() {
                    let x = left;
                    left += width;
                    if table.header {
                        window.paint_quad(fill(
                            Bounds::new(point(x, row_top), size(width, row_height)),
                            self.palette.table_header_background,
                        ));
                    }
                    let border = |window: &mut Window, x, y, w, h| {
                        window.paint_quad(fill(
                            Bounds::new(point(x, y), size(w, h)),
                            self.palette.table_border,
                        ));
                    };
                    if first_row {
                        border(window, x, row_top, width, px(1.0));
                    }
                    border(window, x, row_top + row_height - px(1.0), width, px(1.0));
                    border(window, x, row_top, px(1.0), row_height);
                    if column + 1 == table.columns.len() {
                        border(window, x + width - px(1.0), row_top, px(1.0), row_height);
                    }
                    if let Some(cell) = line.cells.get(column) {
                        let cell_origin = point(
                            bounds.origin.x + cell.x,
                            row_top + line.pad_top - line.table_handle_band,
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
                    }
                }
                continue;
            }
            if let Some(slot) = &line.image {
                let img_top = top + line.pad_top;
                let image_bounds = Bounds::new(
                    point(
                        bounds.origin.x + line.x + px(crate::editor::image::INSET),
                        img_top,
                    ),
                    size(slot.width, slot.height),
                );
                let radii = Corners::all(px(4.0));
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
            }
            let text_top = top + line.pad_top;
            if let (Some(display), Some(shaped)) = (&line.display, &line.shaped) {
                let text_origin = point(bounds.origin.x + line.x, text_top);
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
            if let Some(shaped) = &line.shaped {
                let at = point(bounds.origin.x + line.x, text_top);
                shaped
                    .paint(at, line.line_height, TextAlign::Left, None, window, cx)
                    .ok();
                if crate::emoji_packs::active_id(cx).is_some() {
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
                point(bounds.origin.x, text_top),
                &metrics,
                &self.palette,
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
                        a.checkbox_progress(index, checked)
                    });
                    paint_checkbox(
                        window,
                        point(bounds.origin.x + line.x + a.x, text_top + a.y),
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
