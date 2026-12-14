use super::*;

impl LayoutCache {
    /// Shapes the estimated lines that are near the viewport or hold a `force` offset.
    pub(super) fn fill(
        &mut self,
        layout: Rc<EditorLayout>,
        input: &LayoutInput,
        window: &mut Window,
        cx: &gpui::App,
    ) -> Rc<EditorLayout> {
        let setup = input.setup;
        let visible = input.visible;
        let margin = (visible.1 - visible.0).max(px(200.0));
        let (lo, hi) = (visible.0 - margin, visible.1 + margin);
        let first = layout.lines.partition_point(|l| l.y + l.height < lo);
        let mut need: Vec<usize> = layout
            .lines
            .iter()
            .enumerate()
            .skip(first)
            .take_while(|(_, l)| l.y <= hi)
            .filter(|(_, l)| l.shaped.is_none())
            .map(|(i, _)| i)
            .collect();
        for &offset in input.force {
            if let Some(i) = layout.line_for_index(offset)
                && layout.lines[i].shaped.is_none()
                && !need.contains(&i)
            {
                need.push(i);
            }
        }
        if need.is_empty() {
            return layout;
        }
        let mut lines = layout.lines.clone();
        for i in need {
            let (start, len, wrap_width) = (lines[i].start, lines[i].len, lines[i].wrap_width);
            let raw = &input.text[start..start + len];
            let display = lines[i].display.clone();
            let style_key = setup.key(wrap_width);
            let shaped = match local_marked(input.marked, start, len) {
                Some(local) => shape(
                    raw,
                    display.as_deref(),
                    Some(local),
                    wrap_width,
                    setup,
                    window,
                    cx,
                ),
                None => self.cached(
                    raw,
                    display.as_deref(),
                    style_key,
                    wrap_width,
                    setup,
                    window,
                    cx,
                ),
            };
            lines[i].shaped = Some(shaped);
            let indent = display.as_deref().map_or(0, |d| d.block.indent);
            lines[i].gutter = display
                .as_deref()
                .and_then(|d| d.block.gutter.as_deref())
                .map(|g| self.gutter(list_gutter_text(g, indent), setup, window));
        }
        Rc::new(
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
            .arranged(input, &setup.block_metrics()),
        )
    }
}
