use super::*;

/// A read-only preview of a sample sentence containing `==highlighted==` spans, rendered with
/// the exact same [`run_for`] and [`paint_highlight_segment`] logic as the editor.
pub struct HighlightPreview {
    text: SharedString,
    highlights: Vec<Range<usize>>,
    palette: Palette,
    line_height_multiplier: f32,
}

impl HighlightPreview {
    /// Builds a preview from a sample string where `==...==` marks highlighted spans.
    pub fn new(
        sample: &str,
        style: HighlightStyle,
        color: HighlightColor,
        dark: bool,
        line_height_multiplier: f32,
    ) -> Self {
        let (text, highlights) = parse_highlight_sample(sample);
        Self {
            text: SharedString::from(text),
            highlights,
            palette: Palette {
                dark,
                highlight_style: style,
                highlight_color: color,
                ..Palette::default()
            },
            line_height_multiplier,
        }
    }

    fn build_runs(&self, window: &Window) -> Vec<TextRun> {
        let text_style = window.text_style();
        let font = text_style.font();
        let color = text_style.color;
        let len = self.text.len();
        let mut runs = Vec::new();
        let mut cursor = 0;
        for range in &self.highlights {
            if range.start > cursor {
                runs.push(run_for(
                    RunStyle::default(),
                    range.start - cursor,
                    &font,
                    &font,
                    color,
                    &self.palette,
                ));
            }
            if !range.is_empty() {
                runs.push(run_for(
                    RunStyle {
                        highlight: true,
                        ..RunStyle::default()
                    },
                    range.len(),
                    &font,
                    &font,
                    color,
                    &self.palette,
                ));
            }
            cursor = range.end;
        }
        if cursor < len {
            runs.push(run_for(
                RunStyle::default(),
                len - cursor,
                &font,
                &font,
                color,
                &self.palette,
            ));
        }
        if runs.is_empty() {
            runs.push(run_for(
                RunStyle::default(),
                len,
                &font,
                &font,
                color,
                &self.palette,
            ));
        }
        runs
    }

    fn shape(&self, wrap_width: Option<Pixels>, window: &mut Window) -> (WrappedLine, Pixels) {
        let text_style = window.text_style();
        let font_size = text_style.font_size.to_pixels(window.rem_size());
        let line_height = (font_size * self.line_height_multiplier).max(font_size * 1.4);
        let runs = self.build_runs(window);
        let shaped = window
            .text_system()
            .shape_text(self.text.clone(), font_size, &runs, wrap_width, None)
            .ok()
            .and_then(|lines| lines.into_iter().next())
            .unwrap_or_default();
        (shaped, line_height)
    }
}

/// Strips `==...==` delimiters from `sample` and returns the plain text plus the byte ranges
/// of each highlighted span.
pub(in crate::editor::element) fn parse_highlight_sample(
    sample: &str,
) -> (String, Vec<Range<usize>>) {
    let mut out = String::with_capacity(sample.len());
    let mut ranges = Vec::new();
    let mut rest = sample;
    while let Some(open) = rest.find("==") {
        out.push_str(&rest[..open]);
        let after_open = &rest[open + 2..];
        if let Some(close) = after_open.find("==") {
            let start = out.len();
            out.push_str(&after_open[..close]);
            let end = out.len();
            if end > start {
                ranges.push(start..end);
            }
            rest = &after_open[close + 2..];
        } else {
            out.push_str("==");
            rest = after_open;
        }
    }
    out.push_str(rest);
    (out, ranges)
}

pub struct HighlightPreviewPrepaint {
    shaped: WrappedLine,
    line_height: Pixels,
}

impl Element for HighlightPreview {
    type RequestLayoutState = ();
    type PrepaintState = HighlightPreviewPrepaint;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        _: &mut gpui::App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let text = self.text.clone();
        let highlights = self.highlights.clone();
        let palette = self.palette;
        let line_height_multiplier = self.line_height_multiplier;
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        let id = window.request_measured_layout(style, move |known, available, window, _| {
            let width = known.width.or(match available.width {
                AvailableSpace::Definite(w) => Some(w),
                _ => None,
            });
            let preview = HighlightPreview {
                text: text.clone(),
                highlights: highlights.clone(),
                palette,
                line_height_multiplier,
            };
            let (shaped, line_height) = preview.shape(width, window);
            let measured = shaped.size(line_height);
            Size {
                width: width.unwrap_or(measured.width),
                height: measured.height.max(line_height),
            }
        });
        (id, ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        window: &mut Window,
        _: &mut gpui::App,
    ) -> Self::PrepaintState {
        let (shaped, line_height) = self.shape(Some(bounds.size.width), window);
        HighlightPreviewPrepaint {
            shaped,
            line_height,
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut gpui::App,
    ) {
        paint_highlight_ranges(
            window,
            &self.highlights,
            &prepaint.shaped,
            bounds.origin,
            prepaint.line_height,
            bounds.size.width,
            &self.palette,
        );
        prepaint
            .shaped
            .paint(
                bounds.origin,
                prepaint.line_height,
                TextAlign::Left,
                None,
                window,
                cx,
            )
            .ok();
    }
}
