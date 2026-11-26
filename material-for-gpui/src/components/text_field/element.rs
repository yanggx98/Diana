//! Text layout and painting for [`super::TextField`].
//!
//! One code path serves both modes: the text is shaped with `shape_text` (which splits on `\n`
//! and soft-wraps when given a wrap width). Single-line fields simply never contain a newline
//! and don't wrap; they scroll horizontally instead.

use gpui::{
    AvailableSpace, Bounds, ContentMask, ElementId, ElementInputHandler, Entity, GlobalElementId,
    LayoutId, PaintQuad, Pixels, Point, Size, Style, TextAlign, TextRun, UnderlineStyle, Window,
    WrappedLine, fill, point, prelude::*, px, relative, size,
};
use smallvec::SmallVec;

use super::TextField;
use super::model::{scroll_to_reveal, to_display_index};
use crate::theme::ActiveTheme;

/// Shaped text plus the geometry needed to map between byte indices and pixels.
/// All coordinates are in *content* space: `(0, 0)` is the top-left of the first line.
#[derive(Clone)]
pub(crate) struct TextLayout {
    lines: SmallVec<[WrappedLine; 1]>,
    /// Byte index (in the shaped text) where each hard line starts.
    starts: Vec<usize>,
    /// Content-space y of each hard line.
    y_offsets: Vec<Pixels>,
    pub line_height: Pixels,
    pub total_height: Pixels,
}

impl TextLayout {
    pub fn new(lines: SmallVec<[WrappedLine; 1]>, line_height: Pixels) -> Self {
        let mut starts = Vec::with_capacity(lines.len());
        let mut y_offsets = Vec::with_capacity(lines.len());
        let (mut start, mut y) = (0usize, Pixels::ZERO);
        for line in &lines {
            starts.push(start);
            y_offsets.push(y);
            start += line.len() + 1; // + the '\n' that separated it from the next line
            y += line.size(line_height).height;
        }
        Self {
            lines,
            starts,
            y_offsets,
            line_height,
            total_height: y,
        }
    }

    /// Widest hard line, ignoring soft wraps (only meaningful when not wrapping).
    pub fn max_line_width(&self) -> Pixels {
        self.lines
            .iter()
            .map(|l| l.width())
            .fold(Pixels::ZERO, |a, b| a.max(b))
    }

    fn paragraph_for_index(&self, index: usize) -> usize {
        self.starts
            .partition_point(|&s| s <= index)
            .saturating_sub(1)
    }

    /// Top-left of the caret slot for byte `index`.
    pub fn position_for_index(&self, index: usize) -> Point<Pixels> {
        if self.lines.is_empty() {
            return point(Pixels::ZERO, Pixels::ZERO);
        }
        let p = self.paragraph_for_index(index);
        let line = &self.lines[p];
        let local = index.saturating_sub(self.starts[p]).min(line.len());
        let at = line
            .position_for_index(local, self.line_height)
            .unwrap_or_default();
        point(at.x, at.y + self.y_offsets[p])
    }

    /// Closest byte index to a content-space point (clamped to the text).
    pub fn index_for_point(&self, pt: Point<Pixels>) -> usize {
        if self.lines.is_empty() {
            return 0;
        }
        let y = pt.y.max(Pixels::ZERO);
        let p = self
            .y_offsets
            .partition_point(|&o| o <= y)
            .saturating_sub(1);
        let line = &self.lines[p];
        let height = line.size(self.line_height).height;
        let local_y = (y - self.y_offsets[p])
            .min(height - px(1.0))
            .max(Pixels::ZERO);
        let local = match line.closest_index_for_position(point(pt.x, local_y), self.line_height) {
            Ok(i) | Err(i) => i,
        };
        self.starts[p] + local.min(line.len())
    }

    /// Highlight rectangles (content space) for the byte range `start..end`. `width` is the
    /// width used to fill the lines a selection runs through.
    pub fn selection_rects(&self, start: usize, end: usize, width: Pixels) -> Vec<Bounds<Pixels>> {
        if start >= end {
            return Vec::new();
        }
        let lh = self.line_height;
        let (a, b) = (self.position_for_index(start), self.position_for_index(end));
        let rect =
            |x: Pixels, y: Pixels, w: Pixels| Bounds::new(point(x, y), size(w.max(px(2.0)), lh));
        if a.y == b.y {
            return vec![rect(a.x, a.y, b.x - a.x)];
        }
        let mut rects = vec![rect(a.x, a.y, width - a.x)];
        let mut y = a.y + lh;
        while y < b.y {
            rects.push(rect(Pixels::ZERO, y, width));
            y += lh;
        }
        rects.push(rect(Pixels::ZERO, b.y, b.x));
        rects
    }
}

pub(crate) struct TextElement {
    pub input: Entity<TextField>,
}

pub(crate) struct Prepaint {
    layout: TextLayout,
    selection: Vec<PaintQuad>,
    caret: Option<PaintQuad>,
    scroll: Point<Pixels>,
    max_scroll: Point<Pixels>,
}

impl IntoElement for TextElement {
    type Element = Self;
    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for TextElement {
    type RequestLayoutState = ();
    type PrepaintState = Prepaint;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut gpui::App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let input = self.input.read(cx);
        let lh = window.line_height();
        let mut style = Style::default();
        style.size.width = relative(1.).into();

        if !input.multiline {
            style.size.height = lh.into();
            return (window.request_layout(style, [], cx), ());
        }

        // Multi-line: the height depends on how the text wraps at the width we are given, so
        // measure it. It grows with the content between `rows` and `max_rows` lines.
        let text = input.shown_text();
        let min_height = lh * input.rows as f32;
        let max_height = input.max_rows.map(|m| lh * m as f32);
        let text_style = window.text_style();
        let font_size = text_style.font_size.to_pixels(window.rem_size());
        let run = TextRun {
            len: text.len(),
            font: text_style.font(),
            color: text_style.color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let id = window.request_measured_layout(style, move |known, available, window, _| {
            let width = known.width.or(match available.width {
                AvailableSpace::Definite(w) => Some(w),
                _ => None,
            });
            let lines = window
                .text_system()
                .shape_text(
                    text.clone(),
                    font_size,
                    std::slice::from_ref(&run),
                    width,
                    None,
                )
                .unwrap_or_default();
            let total = lines
                .iter()
                .fold(Pixels::ZERO, |h, l| h + l.size(lh).height);
            let height = max_height.map_or(total, |m| total.min(m)).max(min_height);
            Size {
                width: width.unwrap_or(Pixels::ZERO),
                height,
            }
        });
        (id, ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut gpui::App,
    ) -> Self::PrepaintState {
        let colors = cx.theme().colors.clone();
        let input = self.input.read(cx);
        let style = window.text_style();
        let lh = window.line_height();
        let font_size = style.font_size.to_pixels(window.rem_size());

        let empty = input.content.is_empty();
        let (text, color) = if empty {
            let t = if input.show_placeholder {
                input.placeholder.clone()
            } else {
                "".into()
            };
            (t, colors.on_surface_variant)
        } else {
            (input.shown_text(), style.color)
        };

        // content index -> shaped-text index (they differ only for masked passwords)
        let to_shaped = |i: usize| {
            if input.is_masked() {
                to_display_index(&input.content, i)
            } else {
                i
            }
        };

        let run = TextRun {
            len: text.len(),
            font: style.font(),
            color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let runs: Vec<TextRun> = match input.marked_range.as_ref().filter(|_| !empty) {
            Some(marked) => {
                let (s, e) = (to_shaped(marked.start), to_shaped(marked.end));
                vec![
                    TextRun {
                        len: s,
                        ..run.clone()
                    },
                    TextRun {
                        len: e - s,
                        underline: Some(UnderlineStyle {
                            color: Some(color),
                            thickness: px(1.0),
                            wavy: false,
                        }),
                        ..run.clone()
                    },
                    TextRun {
                        len: text.len() - e,
                        ..run.clone()
                    },
                ]
                .into_iter()
                .filter(|r| r.len > 0)
                .collect()
            }
            None => vec![run],
        };

        let wrap = input.multiline.then_some(bounds.size.width);
        let lines = window
            .text_system()
            .shape_text(text, font_size, &runs, wrap, None)
            .unwrap_or_default();
        let layout = TextLayout::new(lines, lh);

        let cursor = if empty {
            0
        } else {
            to_shaped(input.cursor_offset())
        };
        let caret_at = layout.position_for_index(cursor);
        let content_width = if input.multiline {
            bounds.size.width
        } else {
            layout.max_line_width()
        };

        // scrolling: clamp always; follow the caret only right after it moved or text changed,
        // so the mouse wheel can scroll away from it
        let max_scroll = point(
            (content_width + px(2.0) - bounds.size.width).max(Pixels::ZERO),
            (layout.total_height - bounds.size.height).max(Pixels::ZERO),
        );
        let mut scroll = input.scroll;
        if input.reveal_caret {
            if input.multiline {
                scroll.y = px(scroll_to_reveal(
                    f32::from(scroll.y),
                    f32::from(caret_at.y),
                    f32::from(caret_at.y + lh),
                    f32::from(bounds.size.height),
                    f32::from(max_scroll.y),
                ));
            } else {
                scroll.x = px(scroll_to_reveal(
                    f32::from(scroll.x),
                    f32::from(caret_at.x),
                    f32::from(caret_at.x) + 2.0,
                    f32::from(bounds.size.width),
                    f32::from(max_scroll.x),
                ));
            }
        }
        scroll.x = scroll.x.max(Pixels::ZERO).min(max_scroll.x);
        scroll.y = scroll.y.max(Pixels::ZERO).min(max_scroll.y);
        if !input.multiline {
            scroll.y = Pixels::ZERO;
        } else {
            scroll.x = Pixels::ZERO;
        }

        let origin = bounds.origin - scroll;
        let selection = if empty {
            Vec::new()
        } else {
            let r = &input.selected_range;
            layout
                .selection_rects(to_shaped(r.start), to_shaped(r.end), content_width)
                .into_iter()
                .map(|b| {
                    fill(
                        Bounds::new(origin + b.origin, b.size),
                        colors.primary.opacity(0.3),
                    )
                })
                .collect()
        };

        let caret = (input.selected_range.is_empty() && input.blink_on).then(|| {
            fill(
                Bounds::new(origin + caret_at, size(px(2.0), lh)),
                colors.primary,
            )
        });

        Prepaint {
            layout,
            selection,
            caret,
            scroll,
            max_scroll,
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut gpui::App,
    ) {
        let focus_handle = self.input.read(cx).focus_handle.clone();
        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(bounds, self.input.clone()),
            cx,
        );

        let focused = focus_handle.is_focused(window);
        let origin = bounds.origin - prepaint.scroll;
        let lh = prepaint.layout.line_height;

        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            for quad in prepaint.selection.drain(..) {
                window.paint_quad(quad);
            }
            for (i, line) in prepaint.layout.lines.iter().enumerate() {
                let at = point(origin.x, origin.y + prepaint.layout.y_offsets[i]);
                line.paint(at, lh, TextAlign::Left, None, window, cx).ok();
            }
            if focused && let Some(caret) = prepaint.caret.take() {
                window.paint_quad(caret);
            }
        });

        let layout = prepaint.layout.clone();
        let (scroll, max_scroll) = (prepaint.scroll, prepaint.max_scroll);
        self.input.update(cx, |input, _| {
            input.layout = Some(layout);
            input.last_bounds = Some(bounds);
            input.scroll = scroll;
            input.max_scroll = max_scroll;
            input.reveal_caret = false;
        });
    }
}
