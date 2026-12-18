use super::*;

impl LayoutCache {
    /// Every line, shaped where the cache already knows it and estimated otherwise.
    pub(super) fn skeleton(
        &mut self,
        input: &LayoutInput,
        window: &mut Window,
        cx: &gpui::App,
    ) -> EditorLayout {
        let setup = input.setup;
        let metrics = setup.block_metrics();
        let spans = input.spans.unwrap_or(&[]);
        let hidden_fm = if input.spans.is_some() {
            hidden_front_matter_len(input.text)
        } else {
            0
        };
        let mut style_keys: HashMap<u32, u64> = HashMap::new();
        let mut lines: Vec<LineLayout> = Vec::new();
        let mut start = 0usize;
        // spans sorted by start: those that may touch the current line
        let (mut next, mut active): (usize, Vec<&Span>) = (0, Vec::new());
        let mut preview_block = None;
        let mut active_card: Option<card::CardBlock> = None;
        for raw in input.text.split('\n') {
            let len = raw.len();
            let end = start + len;
            while next < spans.len() && spans[next].range.start <= end {
                active.push(&spans[next]);
                next += 1;
            }
            active.retain(|s| s.range.end >= start);
            let composing = local_marked(input.marked, start, len).is_some();
            let front_matter_hidden = start < hidden_fm;
            if preview_block.is_some_and(|(end, _, _, _, _)| end <= start) {
                preview_block = None;
            }
            if active_card.as_ref().is_some_and(|c| c.range.end <= start) {
                active_card = None;
            }
            if !front_matter_hidden && active_card.is_none() {
                active_card = active.iter().find_map(|span| {
                    if span.range.start < start || span.range.end <= start {
                        return None;
                    }
                    let c = card::extract(input.text, span, input.blocks)?;
                    if input.card_editing.contains(&c.range.start) {
                        return None;
                    }
                    Some(c)
                });
            }
            let card_start = active_card
                .as_ref()
                .filter(|c| c.range.start >= start)
                .map(|c| c.range.start);
            let card_hidden = active_card.as_ref().is_some_and(|c| c.range.start < start);
            if !front_matter_hidden && preview_block.is_none() {
                preview_block = active.iter().find_map(|span| {
                    if span.range.start < start || span.range.end <= start {
                        return None;
                    }
                    let diagram = crate::editor::diagram::extract(input.text, span, input.blocks)?;
                    let mode = input
                        .diagram_views
                        .get(&span.range.start)
                        .copied()
                        .unwrap_or(DiagramView::Rendered);
                    let preview = input.diagrams.get(diagram);
                    let failure = crate::editor::diagram::failure(diagram)
                        .or_else(|| preview.and_then(|result| result.as_ref().err().copied()));
                    Some((
                        span.range.end,
                        span.range.start,
                        mode,
                        preview.and_then(|result| result.as_ref().ok()),
                        failure,
                    ))
                });
            }
            let diagram = preview_block;
            let diagram_block = diagram.map(|(_, at, mode, _, _)| (at, mode));
            let rendered_only = diagram.is_some_and(|(_, _, mode, image, _)| {
                mode == DiagramView::Rendered && image.is_some()
            });
            let diagram_start = diagram
                .filter(|(_, at, _, _, _)| rendered_only && *at >= start)
                .map(|(_, at, _, _, _)| at);
            let diagram_hidden =
                rendered_only && diagram.is_some_and(|(_, at, _, _, _)| at < start);
            let diagram_preview = diagram.and_then(|(span_end, _, mode, image_data, _)| {
                if mode == DiagramView::Both && end >= span_end {
                    let data = image_data?;
                    let natural = data.size(0);
                    let (width, height) = fit(
                        (natural.width.0 as f32 / 1.5, natural.height.0 as f32 / 1.5),
                        input.width - px(2.0 * crate::editor::image::INSET),
                        metrics.image_max_height,
                    );
                    Some(ImageSlot {
                        data: data.clone(),
                        width,
                        height,
                        transparent_svg: true,
                        editable_canvas: false,
                    })
                } else {
                    None
                }
            });
            let has_delete_hint = input
                .delete_hints
                .iter()
                .any(|r| start <= r.start && r.end <= end);
            let display = if (!active.is_empty() || has_delete_hint)
                && !front_matter_hidden
                && diagram_start.is_none()
                && !diagram_hidden
                && card_start.is_none()
                && !card_hidden
            {
                let callout_header = active
                    .iter()
                    .any(|span| span.callout.is_some() && span.range.start == start);
                let in_code_block = active.iter().any(|span| span.kind == SpanKind::CodeBlock);
                let is_heading = active
                    .iter()
                    .any(|span| matches!(span.kind, SpanKind::Heading(_)));
                let is_table_row = active
                    .iter()
                    .any(|span| matches!(span.kind, SpanKind::TableRow { .. }));
                if composing && !callout_header && !in_code_block && !is_heading && !is_table_row {
                    // Keep callout card membership while composing with IME so the composing line
                    // stays inside the card and indented, while text/offsets stay 1:1 with source.
                    let callout = active.iter().find_map(|s| {
                        let c = s.callout.as_ref()?;
                        Some(diana_core::display::CalloutLine {
                            start: s.range.start,
                            header: s.range.start == start,
                            revealed: true,
                            color: c.effective_color(),
                            icon: c.effective_icon().to_owned(),
                            title: c.display_title(),
                            fold: c.fold,
                            has_body: s.range.end > end,
                        })
                    });
                    callout.map(|callout| {
                        let mut d = LineDisplay::plain(raw);
                        d.block.callout = Some(callout);
                        Rc::new(d)
                    })
                } else {
                    let mut display = display_line_with_hints(
                        raw,
                        start,
                        &active,
                        &input.selection,
                        &input.delete_hints,
                    );
                    if let Some((_, at, _, _, Some(failure))) = diagram
                        && at >= start
                        && display.block.code_label.is_some()
                    {
                        display.block.code_label = Some(failure.to_owned());
                    }
                    Some(Rc::new(display))
                }
            } else {
                None
            };
            let block = display.as_ref().map(|d| &d.block);
            let (mut x, mut wrap_width) = line_box(block, input.width, &metrics);
            if card_start.is_some() || diagram_start.is_some() {
                let list_depth: u8 = active
                    .iter()
                    .filter_map(|s| match s.kind {
                        SpanKind::ListItem { depth, .. }
                            if s.range.start <= start && end <= s.range.end =>
                        {
                            Some(depth + 1)
                        }
                        _ => None,
                    })
                    .max()
                    .unwrap_or(0);
                if list_depth > 0 {
                    x = metrics.indent_per_level * f32::from(list_depth - 1) + metrics.gutter_width;
                    wrap_width = (input.width - x).max(px(20.0));
                }
            }
            let has_code = block.is_some_and(|block| block.code != CodeLine::None);
            let opening_diagram_source =
                diagram.is_some_and(|(_, at, _, _, _)| at >= start) && !rendered_only;
            if opening_diagram_source {
                let copy_space = if has_code {
                    BLOCK_CONTROL_SIZE + BLOCK_CONTROL_GAP
                } else {
                    0.0
                };
                let controls = diagram_switcher_width(input.width, has_code)
                    + px(DIAGRAM_SWITCHER_INSET + copy_space + BLOCK_CONTROL_GAP);
                wrap_width = wrap_width.min((input.width - x - controls).max(px(20.0)));
            } else if block.is_some_and(|block| block.code_start && block.code != CodeLine::None) {
                let controls = px(BLOCK_CONTROL_INSET + BLOCK_CONTROL_SIZE + BLOCK_CONTROL_GAP);
                wrap_width = wrap_width.min((input.width - x - controls).max(px(20.0)));
            }
            let style_key = *style_keys
                .entry(f32::from(wrap_width).to_bits())
                .or_insert_with(|| setup.key(wrap_width));
            // a line that is one image: the picture once it is loaded, else its alt text
            let (mut image, mut placeholder) = (None, None);
            if let Some(img) = block.and_then(|b| b.image.as_ref()) {
                match input.images.and_then(|s| s.get(&img.source)) {
                    Some(ImageState::Ready {
                        data,
                        size,
                        is_svg,
                        editable_canvas,
                    }) => {
                        let (w, h) = fit(
                            *size,
                            input.width - px(2.0 * crate::editor::image::INSET),
                            metrics.image_max_height,
                        );
                        image = Some(ImageSlot {
                            data: data.clone(),
                            width: w,
                            height: h,
                            transparent_svg: *is_svg,
                            editable_canvas: *editable_canvas,
                        });
                    }
                    _ => {
                        let alt = if img.alt.is_empty() {
                            "image"
                        } else {
                            &img.alt
                        };
                        placeholder = Some(shape_placeholder(alt, wrap_width, setup, window));
                    }
                }
            }
            if let Some((_, _, _, Some(data), _)) = diagram.filter(|_| diagram_start.is_some()) {
                let natural = data.size(0);
                let (width, height) = fit(
                    (natural.width.0 as f32 / 1.5, natural.height.0 as f32 / 1.5),
                    (input.width - x - px(2.0 * crate::editor::image::INSET)).max(px(120.0)),
                    metrics.image_max_height,
                );
                image = Some(ImageSlot {
                    data: data.clone(),
                    width,
                    height,
                    transparent_svg: true,
                    editable_canvas: false,
                });
            }
            let card_slot = active_card
                .as_ref()
                .filter(|_| card_start.is_some())
                .map(|c| {
                    let style = c.data.style.unwrap_or(setup.palette.card_style);
                    let cover = c
                        .data
                        .image
                        .as_deref()
                        .and_then(|u| input.cards.image(u))
                        .cloned();
                    let favicon = c
                        .data
                        .favicon
                        .as_deref()
                        .and_then(|u| input.cards.image(u))
                        .cloned();
                    let has_desc = c
                        .data
                        .desc
                        .as_deref()
                        .map(str::trim)
                        .is_some_and(|s| !s.is_empty());
                    let inset = if x > Pixels::ZERO {
                        Pixels::ZERO
                    } else {
                        px(2.0 * crate::editor::image::INSET)
                    };
                    let avail = (input.width - x - inset).max(px(120.0));
                    let (width, height) = card_dimensions(style, avail, has_desc, cover.is_some());
                    CardSlot {
                        start: c.range.start,
                        data: c.data.clone(),
                        style,
                        fetch_state: input.cards.fetch_state(&c.data.url),
                        cover,
                        favicon,
                        width,
                        height,
                    }
                });
            let shaped = if composing {
                None // shaped with its underline when it is needed
            } else if image.is_some()
                || card_slot.is_some()
                || diagram_hidden
                || card_hidden
                || front_matter_hidden
            {
                Some(Rc::new(WrappedLine::default()))
            } else if placeholder.is_some() {
                placeholder
            } else {
                self.lookup(raw, display.as_deref(), style_key)
            };
            let (_, line_height) = setup.metrics(display.as_deref());
            let code = block.map_or(CodeLine::None, |b| b.code);
            let indent = block.map_or(0, |b| b.indent);
            let gutter = match (&shaped, block.and_then(|b| b.gutter.as_deref())) {
                (Some(_), Some(g)) => Some(self.gutter(list_gutter_text(g, indent), setup, window)),
                _ => None,
            };
            lines.push(LineLayout {
                start,
                len,
                gutter,
                height: match &shaped {
                    Some(s) => s.size(line_height).height,
                    None => estimate_height(raw, display.as_deref(), wrap_width, setup),
                },
                shaped,
                y: Pixels::ZERO,
                line_height,
                x,
                wrap_width,
                pad_top: Pixels::ZERO,
                outer_top: Pixels::ZERO,
                pad_bottom: Pixels::ZERO,
                quote: block.map_or(0, |b| b.quote),
                code,
                rule: block.is_some_and(|b| b.rule),
                cells: Vec::new(),
                table: None,
                table_handle_band: Pixels::ZERO,
                image,
                diagram_preview,
                diagram_start,
                diagram_block,
                diagram_hidden,
                card: card_slot,
                card_hidden,
                front_matter_hidden,
                callout_folded: false,
                display,
            });
            start += len + 1;
        }
        self.layout_tables(&mut lines, input, window, cx);
        EditorLayout {
            lines,
            line_height: setup.line_height,
            list_guides: Vec::new(),
            total_height: Pixels::ZERO,
            code_boxes: Vec::new(),
            callout_boxes: Vec::new(),
            diagram_boxes: Vec::new(),
            card_boxes: Vec::new(),
            block_boxes: Vec::new(),
            table_boxes: Vec::new(),
        }
        .arranged(input, &metrics)
    }
}
