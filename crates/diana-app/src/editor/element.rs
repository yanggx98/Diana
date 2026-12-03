//! The element that measures, paints and registers input for an [`Editor`].

use std::{ops::Range, rc::Rc, sync::Arc, time::Instant};

use diana_core::display::{LineDisplay, RunStyle, reveal_signature};
use gpui::{
    AvailableSpace, BorderStyle, Bounds, BoxShadow, ContentMask, Corners, DispatchPhase, Edges,
    Element, ElementId, ElementInputHandler, Entity, GlobalElementId, InspectorElementId, LayoutId,
    MouseMoveEvent, PaintQuad, PathBuilder, Pixels, Point, SharedString, Size, Style, TextAlign,
    TextRun, Window, WrappedLine, fill, hsla, point, px, quad, relative, size,
};
use gpui::{ImageAssetLoader, Resource};

use super::{
    Editor, Handle, TableHandle,
    drag::{DragMotion, card_offset},
    image::{self, ImageState, ImageStore},
    layout::{
        DIAGRAM_SWITCHER_WIDTH, DiagramView, DragGeometry, EditorLayout, LayoutInput, TextSetup,
        Visible,
    },
    style::{BlockMetrics, HighlightColor, HighlightStyle, Palette, run_for},
};

pub(crate) struct EditorElement {
    pub editor: Entity<Editor>,
}

pub(crate) struct Prepaint {
    layout: Rc<EditorLayout>,
    search_matches: Vec<PaintQuad>,
    selection: Vec<PaintQuad>,
    caret: Option<PaintQuad>,
    /// The line of the picture the caret is on (the picture is shown selected).
    picture: Option<usize>,
    /// Start byte offset of the rendered link card the caret is on (shown selected with a ring).
    selected_card: Option<usize>,
    /// Font and mono font from the current text style, for painting link cards.
    font: gpui::Font,
    mono_font: gpui::Font,
    /// The outer scroll offset this frame's bounds were laid out with.
    scroll_y: Pixels,
    metrics: BlockMetrics,
    palette: Palette,
    doc_text: SharedString,
}

/// A snapshot of the drag's transforms. The layout remains the hit-test geometry.
struct DragPreview<'a> {
    layout: &'a EditorLayout,
    motion: Rc<DragMotion>,
    source: Handle,
    geometry: DragGeometry,
    offset: Point<Pixels>,
    now: Instant,
}

impl<'a> DragPreview<'a> {
    fn new(editor: &Editor, layout: &'a EditorLayout, bounds: Bounds<Pixels>) -> Option<Self> {
        let drag = editor.block_drag.filter(|drag| drag.active)?;
        let geometry = layout.drag_geometry(drag.source, bounds.size.width)?;
        let source = bounds.origin + geometry.bounds.origin;
        let offset = if matches!(drag.source, Handle::Table(_, TableHandle::Column(_))) {
            point(
                card_offset(editor.last_mouse.x, drag.grab.x, source.x),
                Pixels::ZERO,
            )
        } else {
            point(
                Pixels::ZERO,
                card_offset(editor.last_mouse.y, drag.grab.y, source.y),
            )
        };
        Some(Self {
            layout,
            motion: editor.drag_motion.clone(),
            source: drag.source,
            geometry,
            offset,
            now: Instant::now(),
        })
    }

    fn source_line(&self, index: usize) -> bool {
        (self.geometry.first..=self.geometry.last).contains(&index)
    }

    fn line_shift(&self, line: usize, floating: bool) -> Option<Pixels> {
        if let Handle::Table(_, TableHandle::Column(_)) = self.source {
            return (!floating || self.source_line(line)).then_some(Pixels::ZERO);
        }
        if self.source_line(line) {
            return floating.then_some(self.offset.y);
        }
        if floating {
            return None;
        }
        let item = match self.source {
            Handle::Block(_) => {
                let index = self
                    .layout
                    .block_boxes
                    .partition_point(|block| block.last < line);
                self.layout
                    .block_boxes
                    .get(index)
                    .filter(|block| block.first <= line)
                    .map(|block| block.index)
            }
            Handle::Table(start, TableHandle::Row(_)) => {
                let header = self.layout.line_for_index(start)?;
                let row = line.checked_sub(header + 1);
                row.filter(|&row| row < self.geometry.count)
            }
            Handle::Table(_, TableHandle::Column(_)) => None,
        };
        Some(item.map_or(Pixels::ZERO, |index| self.motion.offset(index, self.now)))
    }

    fn column_shift(&self, line: usize, column: usize, floating: bool) -> Option<Pixels> {
        if self.source_line(line)
            && let Handle::Table(_, TableHandle::Column(from)) = self.source
        {
            return if column == from {
                floating.then_some(self.offset.x)
            } else {
                (!floating).then(|| self.motion.offset(column, self.now))
            };
        }
        Some(Pixels::ZERO)
    }
}

#[derive(Clone, Copy)]
struct PaintPass<'a> {
    preview: Option<&'a DragPreview<'a>>,
    floating: bool,
}

impl PaintPass<'_> {
    fn dy(self, line: usize) -> Option<Pixels> {
        self.preview.map_or(Some(Pixels::ZERO), |preview| {
            preview.line_shift(line, self.floating)
        })
    }

    fn dx(self, line: usize, column: usize) -> Option<Pixels> {
        self.preview.map_or(Some(Pixels::ZERO), |preview| {
            preview.column_shift(line, column, self.floating)
        })
    }

    fn highlight(self, quad: &PaintQuad, origin: Point<Pixels>) -> Option<PaintQuad> {
        let Some(preview) = self.preview else {
            return Some(quad.clone());
        };
        let local = quad.bounds.origin - origin;
        let line = preview.layout.line_for_y(local.y)?;
        let y = self.dy(line)?;
        let x = if let Some(table) = &preview.layout.lines[line].table {
            self.dx(line, super::table::column_at(&table.columns, local.x))?
        } else {
            Pixels::ZERO
        };
        let mut quad = quad.clone();
        quad.bounds.origin += point(x, y);
        Some(quad)
    }
}

/// The part of the editor that is on screen, in the editor's own coordinates. `top` is where
/// the editor starts in window coordinates; without it (or before the first frame) a screenful
/// from the top is assumed.
fn visible_range(editor: &Editor, top: Option<Pixels>) -> Visible {
    if let (Some(scroll), Some(top)) = (&editor.scroll, top) {
        let view = scroll.bounds();
        if view.size.height > Pixels::ZERO {
            return (view.top() - top, view.bottom() - top);
        }
    }
    (Pixels::ZERO, px(900.0))
}

/// Draws a task checkbox in the `slot` (the width of its placeholder text) at `origin`: an outlined
/// square, or a filled one with a tick when `checked`.
/// A code block's copy button: a small rounded square with the usual two-sheets icon, or a
/// tick for a moment after the code was copied.
fn paint_handle(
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

fn paint_diagram_switcher(
    window: &mut Window,
    bar: Bounds<Pixels>,
    active: DiagramView,
    palette: &Palette,
    text_color: gpui::Hsla,
    cx: &mut gpui::App,
) {
    let mut track = fill(
        bar,
        if palette.dark {
            hsla(0.0, 0.0, 0.16, 0.92)
        } else {
            hsla(0.0, 0.0, 0.96, 0.94)
        },
    );
    track.corner_radii = Corners::all(px(6.0));
    track.border_widths = Edges::all(px(1.0));
    track.border_color = palette.code_block_border;
    window.paint_quad(track);

    let seg_w = (bar.size.width - px(4.0)) / 3.0;
    let seg_h = bar.size.height - px(4.0);
    let active_ix = match active {
        DiagramView::Source => 0.0,
        DiagramView::Both => 1.0,
        DiagramView::Rendered => 2.0,
    };
    let thumb_bounds = Bounds::new(
        point(
            bar.origin.x + px(2.0) + seg_w * active_ix,
            bar.origin.y + px(2.0),
        ),
        size(seg_w, seg_h),
    );
    let mut thumb = fill(
        thumb_bounds,
        if palette.dark {
            hsla(0.0, 0.0, 0.28, 1.0)
        } else {
            hsla(0.0, 0.0, 1.0, 1.0)
        },
    );
    thumb.corner_radii = Corners::all(px(4.0));
    thumb.border_widths = Edges::all(px(1.0));
    thumb.border_color = palette.code_block_border;
    window.paint_quad(thumb);

    let labels = [
        (DiagramView::Source, crate::i18n::tr("diagram_source")),
        (DiagramView::Both, crate::i18n::tr("diagram_both")),
        (DiagramView::Rendered, crate::i18n::tr("diagram_rendered")),
    ];
    let font_size = px(11.0);
    let base_font = window.text_style().font();
    for (idx, (mode, label)) in labels.into_iter().enumerate() {
        let is_active = mode == active;
        let color = if is_active {
            text_color
        } else {
            palette.marker
        };
        let mut font = base_font.clone();
        if is_active {
            font.weight = gpui::FontWeight::MEDIUM;
        }
        let run = TextRun {
            len: label.len(),
            font,
            color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let shaped =
            window
                .text_system()
                .shape_line(SharedString::from(label), font_size, &[run], None);
        let seg_left = bar.origin.x + px(2.0) + seg_w * idx as f32;
        let x = seg_left + ((seg_w - shaped.width) * 0.5).max(px(0.0));
        let y = bar.origin.y + (bar.size.height - font_size * 1.2) * 0.5;
        shaped
            .paint(
                point(x, y),
                font_size * 1.2,
                TextAlign::Left,
                None,
                window,
                cx,
            )
            .ok();
    }
}

fn ease_out_cubic(t: f32) -> f32 {
    let inv = 1.0 - t.clamp(0.0, 1.0);
    1.0 - inv * inv * inv
}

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

fn paint_copy_button(
    window: &mut Window,
    button: Bounds<Pixels>,
    copied_progress: Option<f32>,
    alpha: f32,
    palette: &Palette,
) {
    if alpha <= 0.01 {
        return;
    }
    let mut square = fill(button, palette.code_block_background.opacity(alpha));
    square.corner_radii = Corners::all(px(6.0));
    square.border_widths = Edges::all(px(1.0));
    square.border_color = palette.code_block_border.opacity(alpha);
    window.paint_quad(square);
    let unit = button.size.width / 24.0;
    // a point `x`, `y` units from the button's top left (the button is 24 units wide)
    let at = |x: f32, y: f32| point(button.origin.x + unit * x, button.origin.y + unit * y);
    if let Some(p) = copied_progress {
        let e = ease_out_cubic(p);
        paint_checkmark_stroke(
            window,
            at(6.5, 12.5),
            at(10.5, 16.5),
            at(17.5, 8.0),
            e,
            px(1.8),
            palette.checkbox.opacity(alpha),
        );
        return;
    }
    // Two sheets in the style of the Lucide "copy" icon, drawn on its 24-unit grid and centred
    // in the button at 0.6 scale: a rounded square in front and, behind it, the top left corner
    // of another one (only the edges the front one does not cover).
    let stroke = px(1.3);
    let marker = palette.marker.opacity(alpha);
    let icon = |x: f32, y: f32| at(4.8 + x * 0.6, 4.8 + y * 0.6);
    let front = Bounds::new(icon(8.0, 8.0), size(unit * 8.4, unit * 8.4));
    window.paint_quad(quad(
        front,
        px(1.6),
        hsla(0.0, 0.0, 0.0, 0.0),
        Edges::all(stroke),
        marker,
        BorderStyle::Solid,
    ));
    let mut back = PathBuilder::stroke(stroke);
    back.move_to(icon(4.0, 16.0));
    back.curve_to(icon(2.0, 14.0), icon(2.0, 16.0));
    back.line_to(icon(2.0, 4.0));
    back.curve_to(icon(4.0, 2.0), icon(2.0, 2.0));
    back.line_to(icon(14.0, 2.0));
    back.curve_to(icon(16.0, 4.0), icon(16.0, 2.0));
    if let Ok(path) = back.build() {
        window.paint_path(path, marker);
    }
}

/// Paints high-resolution pack images over emoji graphemes whose system glyphs were hidden during
/// shaping.
fn paint_line_emojis(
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
    let mut pos = 0;
    while pos < text.len() {
        let end = diana_core::motion::next_grapheme(text, pos);
        if end <= pos {
            break;
        }
        let g = &text[pos..end];
        if !g.is_ascii()
            && let Some(img_data) = crate::emoji_packs::render_image_for(g, cx)
            && let (Some(a), Some(b)) = (
                shaped.position_for_index(pos, line_height),
                shaped.position_for_index(end, line_height),
            )
            && a.y == b.y
        {
            let advance = (b.x - a.x).max(px(0.0));
            let side = advance.max(line_height * 0.72).min(line_height * 0.92);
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
        pos = end;
    }
}

/// Paints rounded pill backgrounds behind inline `` `code` `` spans.
fn paint_line_inline_code(
    window: &mut Window,
    display: &LineDisplay,
    shaped: &WrappedLine,
    origin: Point<Pixels>,
    line_height: Pixels,
    wrap_width: Pixels,
    palette: &Palette,
) {
    let mut ranges: Vec<Range<usize>> = Vec::new();
    for run in &display.runs {
        if !run.style.code || run.style.marker || run.style.block_code || run.range.is_empty() {
            continue;
        }
        if let Some(last) = ranges.last_mut()
            && last.end == run.range.start
        {
            last.end = run.range.end;
        } else {
            ranges.push(run.range.clone());
        }
    }
    if ranges.is_empty() {
        return;
    }
    let lh = line_height;
    let lh_f = f32::from(lh).max(1.0);
    let inset_y = (lh_f * 0.13).clamp(1.5, 4.0);
    let pad_x = 2.5_f32;
    let border = hsla(
        palette.code_block_border.h,
        palette.code_block_border.s,
        palette.code_block_border.l,
        palette.code_block_border.a * 0.55,
    );
    let paint_pill = |window: &mut Window, x: Pixels, y: Pixels, w: Pixels| {
        let rect = Bounds::new(
            point(x - px(pad_x), y + px(inset_y)),
            size(w + px(pad_x * 2.0), px((lh_f - inset_y * 2.0).max(2.0))),
        );
        window.paint_quad(quad(
            rect,
            px(4.5),
            palette.code_background,
            Edges::all(px(1.0)),
            border,
            BorderStyle::Solid,
        ));
    };
    for range in &ranges {
        let Some(p0) = shaped.position_for_index(range.start, lh) else {
            continue;
        };
        let Some(p1) = shaped.position_for_index(range.end, lh) else {
            continue;
        };
        if (p0.y - p1.y).abs() < px(0.5) {
            let w = (p1.x - p0.x).max(px(2.0));
            paint_pill(window, origin.x + p0.x, origin.y + p0.y, w);
        } else {
            let rows = ((f32::from(p1.y - p0.y) / lh_f).round() as usize) + 1;
            let row_right = wrap_width.max(p0.x + px(2.0));
            for row in 0..rows {
                let y = origin.y + p0.y + lh * row as f32;
                let left = if row == 0 { origin.x + p0.x } else { origin.x };
                let right = if row + 1 == rows {
                    origin.x + p1.x
                } else {
                    origin.x + row_right
                };
                if right > left + px(1.0) {
                    paint_pill(window, left, y, right - left);
                }
            }
        }
    }
}

/// Paints custom `==highlight==` decorations behind one shaped line (or table cell).
/// Styles `Flat` and `Wavy` are rendered natively via `TextRun` and skipped here.
fn paint_line_highlights(
    window: &mut Window,
    display: &LineDisplay,
    shaped: &WrappedLine,
    origin: Point<Pixels>,
    line_height: Pixels,
    wrap_width: Pixels,
    palette: &Palette,
) {
    if matches!(
        palette.highlight_style,
        HighlightStyle::Flat | HighlightStyle::Wavy
    ) {
        return;
    }
    let mut ranges: Vec<std::ops::Range<usize>> = Vec::new();
    for run in &display.runs {
        let active = run.style.highlight
            && !run.style.marker
            && !run.style.block_code
            && !run.style.front_matter;
        if !active || run.range.is_empty() {
            continue;
        }
        if let Some(last) = ranges.last_mut()
            && last.end == run.range.start
        {
            last.end = run.range.end;
        } else {
            ranges.push(run.range.clone());
        }
    }
    if ranges.is_empty() {
        return;
    }
    paint_highlight_ranges(
        window,
        &ranges,
        shaped,
        origin,
        line_height,
        wrap_width,
        palette,
    );
}

fn paint_highlight_ranges(
    window: &mut Window,
    ranges: &[Range<usize>],
    shaped: &WrappedLine,
    origin: Point<Pixels>,
    line_height: Pixels,
    wrap_width: Pixels,
    palette: &Palette,
) {
    if matches!(
        palette.highlight_style,
        HighlightStyle::Flat | HighlightStyle::Wavy
    ) || ranges.is_empty()
    {
        return;
    }
    let lh = line_height;
    let lh_f = f32::from(lh).max(1.0);
    for range in ranges {
        let Some(p0) = shaped.position_for_index(range.start, lh) else {
            continue;
        };
        let Some(p1) = shaped.position_for_index(range.end, lh) else {
            continue;
        };
        if (p0.y - p1.y).abs() < px(0.5) {
            let w = (p1.x - p0.x).max(px(2.0));
            let rect = Bounds::new(origin + p0, size(w, lh));
            paint_highlight_segment(window, rect, palette);
        } else {
            let rows = ((f32::from(p1.y - p0.y) / lh_f).round() as usize) + 1;
            let row_right = wrap_width.max(p0.x + px(2.0));
            for row in 0..rows {
                let y = origin.y + p0.y + lh * row as f32;
                let left = if row == 0 { origin.x + p0.x } else { origin.x };
                let right = if row + 1 == rows {
                    origin.x + p1.x
                } else {
                    origin.x + row_right
                };
                if right > left + px(1.0) {
                    let rect = Bounds::new(point(left, y), size(right - left, lh));
                    paint_highlight_segment(window, rect, palette);
                }
            }
        }
    }
}

fn paint_highlight_segment(window: &mut Window, rect: Bounds<Pixels>, palette: &Palette) {
    let tones = palette.highlight_color.tones(palette.dark);
    let x = f32::from(rect.origin.x);
    let y = f32::from(rect.origin.y);
    let w = f32::from(rect.size.width);
    let h = f32::from(rect.size.height);
    let accent = hsla(
        tones.strong.h,
        tones.strong.s,
        tones.strong.l,
        if palette.dark { 0.76 } else { 0.72 },
    );

    match palette.highlight_style {
        HighlightStyle::Flat | HighlightStyle::Wavy => {}
        HighlightStyle::Pill => {
            let b = Bounds::new(
                point(px(x - 2.0), px(y + h * 0.08)),
                size(px(w + 4.0), px(h * 0.84)),
            );
            window.paint_quad(fill(b, tones.mid_bg).corner_radii(Corners::all(px(4.0))));
        }
        HighlightStyle::HalfStroke => {
            let b = Bounds::new(
                point(px(x - 1.5), px(y + h * 0.54)),
                size(px(w + 3.0), px(h * 0.36)),
            );
            window.paint_quad(fill(b, tones.strong).corner_radii(Corners::all(px(2.5))));
        }
        HighlightStyle::TintUnderline => {
            let top = Bounds::new(
                point(px(x - 2.0), px(y + h * 0.08)),
                size(px(w + 4.0), px(h * 0.82)),
            );
            window.paint_quad(fill(top, tones.soft_bg).corner_radii(Corners {
                top_left: px(3.0),
                top_right: px(3.0),
                bottom_left: px(1.0),
                bottom_right: px(1.0),
            }));
            let bar = Bounds::new(
                point(px(x - 2.0), px(y + h * 0.86)),
                size(px(w + 4.0), px(2.0)),
            );
            window.paint_quad(fill(bar, accent).corner_radii(Corners::all(px(1.0))));
        }
        HighlightStyle::Underline => {
            let bar = Bounds::new(
                point(px(x - 1.0), px(y + h * 0.84)),
                size(px(w + 2.0), px(2.5)),
            );
            window.paint_quad(fill(bar, accent).corner_radii(Corners::all(px(1.25))));
        }
        HighlightStyle::Badge => {
            let b = Bounds::new(
                point(px(x - 2.5), px(y + h * 0.08)),
                size(px(w + 5.0), px(h * 0.84)),
            );
            window.paint_quad(fill(b, tones.soft_bg).corner_radii(Corners::all(px(4.0))));
        }
        HighlightStyle::DualStroke => {
            let wash = Bounds::new(
                point(px(x - 2.0), px(y + h * 0.12)),
                size(px(w + 4.0), px(h * 0.78)),
            );
            window.paint_quad(fill(wash, tones.soft_bg).corner_radii(Corners::all(px(3.0))));
            let band = Bounds::new(
                point(px(x - 2.0), px(y + h * 0.56)),
                size(px(w + 4.0), px(h * 0.34)),
            );
            window.paint_quad(fill(band, tones.strong).corner_radii(Corners {
                top_left: px(1.5),
                top_right: px(1.5),
                bottom_left: px(3.0),
                bottom_right: px(3.0),
            }));
        }
        HighlightStyle::SketchBrush => {
            let pt = |fx: f32, fy: f32| point(px(x - 2.0 + (w + 4.0) * fx), px(y + h * fy));
            // Softer upper brush pass
            let mut soft = PathBuilder::fill();
            soft.move_to(pt(0.01, 0.36));
            soft.curve_to(pt(0.99, 0.28), pt(0.50, 0.26));
            soft.line_to(pt(0.98, 0.64));
            soft.curve_to(pt(0.02, 0.70), pt(0.50, 0.68));
            soft.close();
            if let Ok(path) = soft.build() {
                window.paint_path(path, tones.soft_bg);
            }
            // Stronger lower chisel-tip marker stroke
            let mut bold = PathBuilder::fill();
            bold.move_to(pt(0.02, 0.64));
            bold.curve_to(pt(0.98, 0.52), pt(0.48, 0.58));
            bold.line_to(pt(1.00, 0.84));
            bold.curve_to(pt(0.00, 0.90), pt(0.52, 0.89));
            bold.close();
            if let Ok(path) = bold.build() {
                window.paint_path(path, tones.strong);
            }
        }
        HighlightStyle::SketchDouble => {
            let pt = |fx: f32, fy: f32| point(px(x - 1.5 + (w + 3.0) * fx), px(y + h * fy));
            let mut line1 = PathBuilder::stroke(px(2.0));
            line1.move_to(pt(0.00, 0.86));
            line1.curve_to(pt(1.00, 0.82), pt(0.48, 0.80));
            if let Ok(path) = line1.build() {
                window.paint_path(path, accent);
            }
            let soft_stroke = hsla(
                tones.strong.h,
                tones.strong.s,
                tones.strong.l,
                if palette.dark { 0.45 } else { 0.42 },
            );
            let mut line2 = PathBuilder::stroke(px(1.4));
            line2.move_to(pt(0.03, 0.95));
            line2.curve_to(pt(0.97, 0.92), pt(0.54, 0.98));
            if let Ok(path) = line2.build() {
                window.paint_path(path, soft_stroke);
            }
        }
        HighlightStyle::SketchCircle => {
            let pad_x = 4.5_f32;
            let l = x - pad_x;
            let r = x + w + pad_x;
            let t = y + h * 0.08;
            let b = y + h * 0.94;
            let mid_x = (l + r) * 0.5;
            let mid_y = (t + b) * 0.5;
            let mut loop_path = PathBuilder::stroke(px(1.7));
            loop_path.move_to(point(px(l + (r - l) * 0.08), px(t + 1.5)));
            // Top arch
            loop_path.curve_to(
                point(px(r - 2.0), px(t + 3.0)),
                point(px(mid_x), px(t - 2.5)),
            );
            // Right curve
            loop_path.curve_to(
                point(px(r - 3.0), px(b - 1.5)),
                point(px(r + 3.0), px(mid_y)),
            );
            // Bottom arch
            loop_path.curve_to(
                point(px(l + 3.0), px(b - 2.0)),
                point(px(mid_x), px(b + 2.5)),
            );
            // Left curve + slight organic overshoot at the top-left
            loop_path.curve_to(
                point(px(l + 2.5), px(t + 2.5)),
                point(px(l - 3.0), px(mid_y)),
            );
            loop_path.curve_to(
                point(px(l + (r - l) * 0.30), px(t + 0.5)),
                point(px(l + (r - l) * 0.16), px(t - 1.5)),
            );
            if let Ok(path) = loop_path.build() {
                window.paint_path(path, accent);
            }
        }
    }
}

fn paint_checkbox(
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

/// Asks gpui to load the local images in `wanted` and records what came back. Addresses that
/// are not local files fail at once without any I/O. Returns whether any state changed (the
/// layout then needs another pass).
fn load_images(
    images: &Rc<std::cell::RefCell<ImageStore>>,
    wanted: Vec<String>,
    window: &mut Window,
    cx: &mut gpui::App,
) -> bool {
    let base = images.borrow().base_dir.clone();
    let mut changed = false;
    for source in wanted {
        if matches!(
            images.borrow().get(&source),
            Some(ImageState::Ready { .. } | ImageState::Failed)
        ) {
            continue;
        }
        let state = match base.as_deref().and_then(|b| image::resolve(b, &source)) {
            None => ImageState::Failed,
            Some(path) => {
                let resource = Resource::Path(Arc::from(path.as_path()));
                match window.use_asset::<ImageAssetLoader>(&resource, cx) {
                    Some(Ok(data)) => {
                        let natural = data.size(0);
                        let scale = window.scale_factor();
                        ImageState::Ready {
                            size: (
                                natural.width.0 as f32 / scale,
                                natural.height.0 as f32 / scale,
                            ),
                            data,
                        }
                    }
                    Some(Err(_)) => ImageState::Failed,
                    None => ImageState::Loading,
                }
            }
        };
        changed |= images.borrow_mut().set(&source, state);
    }
    changed
}

fn text_setup(window: &Window, editor: &Editor, cx: &gpui::App) -> TextSetup {
    let style = window.text_style();
    TextSetup {
        font: style.font(),
        mono_font: editor.mono_font.clone(),
        font_size: style.font_size.to_pixels(window.rem_size()),
        color: style.color,
        line_height: window.line_height(),
        palette: editor.palette,
        typography: editor.typography,
        emoji_pack_key: crate::emoji_packs::active_pack_key(cx),
    }
}

/// The layout of the editor's current text, selection and mode.
fn layout_for(
    editor: &Editor,
    width: Pixels,
    setup: &TextSetup,
    visible: Visible,
    force: &[usize],
    window: &mut Window,
    cx: &gpui::App,
) -> Rc<EditorLayout> {
    let spans = editor.spans();
    let blocks = editor.blocks();
    let selection = editor.doc.selection().range();
    let reveal = spans
        .as_ref()
        .map_or(0, |s| reveal_signature(s, &selection));
    let images = editor.images.borrow();
    let input = LayoutInput {
        text: editor.doc.text(),
        width,
        setup,
        marked: editor.marked_range.as_ref(),
        version: editor.version,
        spans: spans.as_deref().map(Vec::as_slice),
        blocks: blocks.as_deref().map_or(&[], Vec::as_slice),
        selection,
        reveal,
        images: Some(&images),
        diagrams: &editor.diagrams,
        callout_folds: &editor.callout_folds,
        callout_fold_rev: editor.callout_fold_rev,
        diagram_views: &editor.diagram_views,
        diagram_view_rev: editor.diagram_view_rev,
        cards: &editor.cards.borrow(),
        card_editing: &editor.card_editing,
        card_edit_rev: editor.card_edit_rev,
        visible,
        force,
    };
    editor.cache.borrow_mut().layout(&input, window, cx)
}

impl Element for EditorElement {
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
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut gpui::App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let entity = self.editor.clone();
        let setup = text_setup(window, self.editor.read(cx), cx);
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        let id = window.request_measured_layout(style, move |known, available, window, cx| {
            let width = known.width.or(match available.width {
                AvailableSpace::Definite(w) => Some(w),
                _ => None,
            });
            let width = width.unwrap_or(Pixels::ZERO);
            let editor = entity.read(cx);
            let visible = visible_range(editor, editor.last_bounds.map(|b| b.origin.y));
            let layout = layout_for(editor, width, &setup, visible, &[], window, cx);
            Size {
                width,
                height: layout.total_height.max(setup.line_height),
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
        cx: &mut gpui::App,
    ) -> Self::PrepaintState {
        let editor = self.editor.read(cx);
        let scroll_y = editor
            .scroll
            .as_ref()
            .map_or(Pixels::ZERO, |s| s.offset().y);
        let palette = editor.palette;
        let setup = text_setup(window, editor, cx);
        let selection = editor.doc.selection();
        let visible = visible_range(editor, Some(bounds.origin.y));
        let mut force = vec![selection.head, selection.anchor];
        let mut layout = layout_for(
            editor,
            bounds.size.width,
            &setup,
            visible,
            &force,
            window,
            cx,
        );
        if let Some(preview) = DragPreview::new(editor, &layout, bounds) {
            // A lifted block can still be visible after its source has scrolled off screen.
            for (index, line) in layout
                .lines
                .iter()
                .enumerate()
                .filter(|(_, line)| line.shaped.is_none())
            {
                let Some(dy) = preview
                    .line_shift(index, false)
                    .or_else(|| preview.line_shift(index, true))
                else {
                    continue;
                };
                let top = line.y + dy;
                if top + line.height >= visible.0 && top <= visible.1 {
                    force.push(line.start);
                }
            }
            if force.len() > 2 {
                layout = layout_for(
                    editor,
                    bounds.size.width,
                    &setup,
                    visible,
                    &force,
                    window,
                    cx,
                );
            }
        }
        let preview = DragPreview::new(editor, &layout, bounds);
        let head_at = layout.position_for_index(selection.head);
        let caret_height = layout.line_height_at(selection.head);
        let images = editor.images.clone();
        let cards_store = editor.cards.clone();
        // the images on and near the screen
        let near = (visible.1 - visible.0).max(px(200.0));
        let mut wanted_card_urls: Vec<String> = Vec::new();
        for cbox in &layout.card_boxes {
            if cbox.rect.origin.y + cbox.rect.size.height >= visible.0 - near
                && cbox.rect.origin.y <= visible.1 + near
                && let Some(slot) = &layout.lines[cbox.line].card
            {
                if let Some(u) = slot.data.image.as_deref()
                    && !u.trim().is_empty()
                {
                    wanted_card_urls.push(u.to_owned());
                }
                if let Some(u) = slot.data.favicon.as_deref()
                    && !u.trim().is_empty()
                {
                    wanted_card_urls.push(u.to_owned());
                }
            }
        }
        let wanted: Vec<String> = layout
            .lines
            .iter()
            .enumerate()
            .filter(|(i, l)| {
                let dy = preview
                    .as_ref()
                    .and_then(|preview| {
                        preview
                            .line_shift(*i, false)
                            .or_else(|| preview.line_shift(*i, true))
                    })
                    .unwrap_or_default();
                let top = l.y + dy;
                top + l.height >= visible.0 - near && top <= visible.1 + near
            })
            .filter_map(|(_, l)| l.display.as_deref()?.block.image.as_ref())
            .map(|i| i.source.clone())
            .collect();

        // after a jump: bring the caret's line to the top of the view, once the layout agrees
        if editor.align_top.get() > 0
            && let Some(scroll) = &editor.scroll
        {
            let wanted = scroll.bounds().top() + px(12.0);
            let off_by = wanted - (bounds.origin.y + head_at.y);
            let mut offset = scroll.offset();
            offset.y += off_by;
            offset.y = offset.y.min(Pixels::ZERO).max(-scroll.max_offset().y);
            if off_by.abs() < px(1.0) || offset == scroll.offset() {
                editor.align_top.set(0);
            } else {
                editor.align_top.set(editor.align_top.get() - 1);
                scroll.set_offset(offset);
                window.refresh();
            }
        // keep the caret inside the outer scroll container after it moved or text changed
        } else if editor.reveal_caret
            && let Some(scroll) = &editor.scroll
        {
            let view = scroll.bounds();
            let top = bounds.origin.y + head_at.y;
            let bottom = top + caret_height;
            let margin = px(24.0);
            let mut offset = scroll.offset();
            if top < view.top() + margin {
                offset.y += view.top() + margin - top;
            } else if bottom > view.bottom() - margin {
                offset.y -= bottom - (view.bottom() - margin);
            }
            offset.y = offset.y.min(Pixels::ZERO);
            if offset != scroll.offset() {
                scroll.set_offset(offset);
                window.refresh();
            }
        }

        let origin = bounds.origin;
        let clip = window.content_mask().bounds;
        let mut match_quads = Vec::new();
        if !editor.search_matches.is_empty() && !layout.lines.is_empty() {
            let first_vis = layout
                .lines
                .iter()
                .position(|l| l.y + l.height >= visible.0)
                .unwrap_or(0);
            let last_vis = layout
                .lines
                .iter()
                .rposition(|l| l.y <= visible.1)
                .unwrap_or(layout.lines.len() - 1);
            if first_vis <= last_vis {
                let (vis_start, vis_end) = if preview.is_some() {
                    (0, editor.doc.text().len())
                } else {
                    (
                        layout.lines[first_vis].start,
                        layout.lines[last_vis].start + layout.lines[last_vis].len,
                    )
                };
                let lo = editor
                    .search_matches
                    .partition_point(|r| r.end <= vis_start);
                for (idx, r) in editor.search_matches.iter().enumerate().skip(lo) {
                    if r.start > vis_end {
                        break;
                    }
                    let color = if editor.active_match == Some(idx) {
                        palette.search_active_match
                    } else {
                        palette.search_match
                    };
                    for b in layout.selection_rects(r.start, r.end, bounds.size.width) {
                        let b = Bounds::new(origin + b.origin, b.size);
                        if preview.is_some()
                            || (b.bottom() >= clip.top() && b.top() <= clip.bottom())
                        {
                            match_quads.push(fill(b, color));
                        }
                    }
                }
            }
        }
        let range = selection.range();
        let rects = layout.selection_rects(range.start, range.end, bounds.size.width);
        let selection_quads = rects
            .into_iter()
            .map(|b| Bounds::new(origin + b.origin, b.size))
            .filter(|b| preview.is_some() || (b.bottom() >= clip.top() && b.top() <= clip.bottom()))
            .map(|b| fill(b, palette.selection))
            .collect();
        // a picture on its own line is selected as a whole, with a ring, not by a caret
        let picture = selection
            .is_empty()
            .then(|| layout.picture_line_index(selection.head))
            .flatten();
        let selected_card = selection
            .is_empty()
            .then(|| layout.card_at_start(selection.head).map(|c| c.start))
            .flatten();
        let caret =
            (selection.is_empty() && picture.is_none() && selected_card.is_none()).then(|| {
                fill(
                    Bounds::new(origin + head_at, size(px(2.0), caret_height)),
                    palette.caret,
                )
            });
        let metrics = setup.block_metrics();
        let font = setup.font.clone();
        let mono_font = setup.mono_font.clone();
        // start loading images (the editor is not borrowed any more)
        let mut needs_refresh = load_images(&images, wanted, window, cx);
        let mut card_downloads = Vec::new();
        for url in wanted_card_urls {
            let need_dl = cards_store.borrow_mut().ensure_image_path(&url);
            if need_dl {
                card_downloads.push(url);
                continue;
            }
            if cards_store.borrow().image(&url).is_some() {
                continue;
            }
            let cached_path = cards_store.borrow().image_path(&url).cloned();
            if let Some(path) = cached_path {
                let resource = Resource::Path(Arc::from(path.as_path()));
                match window.use_asset::<ImageAssetLoader>(&resource, cx) {
                    Some(Ok(data)) => {
                        let img = crate::link_card::CardImage { data };
                        needs_refresh |= cards_store.borrow_mut().set_decoded_image(&url, img);
                    }
                    Some(Err(_)) => {
                        cards_store.borrow_mut().mark_image_failed(&url);
                    }
                    None => {}
                }
            }
        }
        if !card_downloads.is_empty() {
            self.editor
                .update(cx, |e, cx| e.queue_card_images(card_downloads, cx));
        }
        if needs_refresh {
            window.refresh();
        }
        let doc_text = if crate::emoji_packs::active_id(cx).is_some() {
            SharedString::from(self.editor.read(cx).doc.text().to_owned())
        } else {
            SharedString::default()
        };
        Prepaint {
            layout,
            search_matches: match_quads,
            selection: selection_quads,
            caret,
            picture,
            selected_card,
            font,
            mono_font,
            scroll_y,
            metrics,
            palette,
            doc_text,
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
        let focus = self.editor.read(cx).focus.clone();
        window.handle_input(
            &focus,
            ElementInputHandler::new(bounds, self.editor.clone()),
            cx,
        );

        // mouse moves and releases anywhere in the window drive a drag that began here
        let editor = self.editor.clone();
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble {
                editor.update(cx, |e, cx| e.on_mouse_move(event, window, cx));
            }
        });
        let editor = self.editor.clone();
        window.on_mouse_event(move |_: &gpui::MouseUpEvent, phase, _, cx| {
            if phase == DispatchPhase::Bubble {
                editor.update(cx, |e, _| e.drag = None);
            }
        });

        let focused = focus.is_focused(window);
        let palette = prepaint.palette;
        let editor = self.editor.read(cx);
        let preview = DragPreview::new(editor, &prepaint.layout, bounds);
        let active_handle = if preview.is_none() && editor.handles_visible() {
            editor
                .highlighted_block
                .map(|i| (i, true))
                .or(editor.hovered_block)
        } else {
            None
        };
        let copied_info = editor.copied_code.map(|(line, stamp)| {
            let p = (stamp.elapsed().as_secs_f32() / 0.14).clamp(0.0, 1.0);
            (line, p)
        });
        let active_copy = if preview.is_none() {
            copied_info.map(|(l, _)| l).or(editor.hovered_code)
        } else {
            None
        };
        let smooth_caret_on = cx.try_global::<super::SmoothCaret>().is_none_or(|s| s.0);
        let dragging_selection = editor.drag.is_some();
        let (blink_alpha, blink_wake) = if focused && preview.is_none() {
            editor.caret_blink_state(cx)
        } else {
            (0.0, None)
        };
        let blink_pending = editor.blink_pending.clone();
        let diagram_rendering = editor.diagrams.rendering;
        let has_loading_card = prepaint.layout.card_boxes.iter().any(|cbox| {
            prepaint.layout.lines[cbox.line]
                .card
                .as_ref()
                .is_some_and(|s| s.fetch_state == crate::link_card::FetchState::Loading)
        });
        let has_loading_diagram = diagram_rendering
            && prepaint
                .layout
                .code_boxes
                .iter()
                .any(|cb| prepaint.layout.lines[cb.first].diagram_block.is_some());
        let any_loading = has_loading_card || has_loading_diagram;
        let anim_rc = editor.anim.clone();
        let now = std::time::Instant::now();
        let (handle_draw, copy_draw, caret_draw_bounds, loading_pulse, needs_frame) = {
            let mut anim = anim_rc.borrow_mut();
            let dt = anim.last_frame.map_or(1.0 / 60.0, |last| {
                now.duration_since(last).as_secs_f32().clamp(0.001, 0.05)
            });
            // Block drag handle fade (100ms in, 140ms out)
            let handle_moving = match (active_handle, anim.handle) {
                (Some((idx, hover)), Some((prev_idx, _, alpha))) if prev_idx == idx => {
                    let next = (alpha + dt / 0.10).min(1.0);
                    anim.handle = Some((idx, hover, next));
                    next < 1.0
                }
                (Some((idx, hover)), _) => {
                    let next = (dt / 0.10).min(1.0);
                    anim.handle = Some((idx, hover, next));
                    next < 1.0
                }
                (None, Some((prev_idx, hover, alpha))) => {
                    let next = alpha - dt / 0.14;
                    if next <= 0.0 {
                        anim.handle = None;
                        false
                    } else {
                        anim.handle = Some((prev_idx, hover, next));
                        true
                    }
                }
                (None, None) => false,
            };
            // Code block copy button fade (100ms in, 140ms out)
            let copy_moving = match (active_copy, anim.copy_btn) {
                (Some(line), Some((prev_line, alpha))) if prev_line == line => {
                    let next = (alpha + dt / 0.10).min(1.0);
                    anim.copy_btn = Some((line, next));
                    next < 1.0
                }
                (Some(line), _) => {
                    let next = (dt / 0.10).min(1.0);
                    anim.copy_btn = Some((line, next));
                    next < 1.0
                }
                (None, Some((prev_line, alpha))) => {
                    let next = alpha - dt / 0.14;
                    if next <= 0.0 {
                        anim.copy_btn = None;
                        false
                    } else {
                        anim.copy_btn = Some((prev_line, next));
                        true
                    }
                }
                (None, None) => false,
            };
            // Task checkbox toggle progress (140ms check, 110ms uncheck)
            anim.checkboxes.retain_mut(|(_, p, target)| {
                if *target {
                    *p = (*p + dt / 0.14).min(1.0);
                    *p < 1.0
                } else {
                    *p = (*p - dt / 0.11).max(0.0);
                    *p > 0.0
                }
            });
            let checkbox_moving = !anim.checkboxes.is_empty();
            // Smooth caret glide in editor-local coordinates
            let (caret_local, caret_moving) = if let Some(target_quad) = prepaint
                .caret
                .as_ref()
                .filter(|_| focused && preview.is_none())
            {
                let target = Bounds::new(
                    target_quad.bounds.origin - bounds.origin,
                    target_quad.bounds.size,
                );
                if !smooth_caret_on || dragging_selection {
                    anim.caret_visual = Some(target);
                    (Some(target), false)
                } else if let Some(cur) = anim.caret_visual {
                    let dy = f32::from(target.origin.y - cur.origin.y);
                    let dx = f32::from(target.origin.x - cur.origin.x);
                    let dh = f32::from(target.size.height - cur.size.height);
                    if dy.abs() > 120.0 || (dx.abs() < 0.35 && dy.abs() < 0.35 && dh.abs() < 0.35) {
                        anim.caret_visual = Some(target);
                        (Some(target), false)
                    } else {
                        let f = 1.0 - (-34.0 * dt).exp();
                        let next = Bounds::new(
                            point(cur.origin.x + px(dx * f), cur.origin.y + px(dy * f)),
                            size(target.size.width, cur.size.height + px(dh * f)),
                        );
                        anim.caret_visual = Some(next);
                        (Some(next), true)
                    }
                } else {
                    anim.caret_visual = Some(target);
                    (Some(target), false)
                }
            } else {
                anim.caret_visual = None;
                (None, false)
            };
            let copied_check_moving = copied_info.is_some_and(|(_, p)| p < 1.0);
            let blink_fading = blink_wake == Some(std::time::Duration::ZERO);
            let loading_pulse = if any_loading {
                let epoch = *anim.loading_epoch.get_or_insert(now);
                let elapsed = now.duration_since(epoch).as_secs_f32();
                0.5 * (1.0 - (elapsed * std::f32::consts::PI * 1.4).cos())
            } else {
                anim.loading_epoch = None;
                0.0
            };
            let needs_frame = handle_moving
                || copy_moving
                || checkbox_moving
                || caret_moving
                || copied_check_moving
                || blink_fading
                || any_loading;
            anim.last_frame = if needs_frame { Some(now) } else { None };
            (
                anim.handle,
                anim.copy_btn,
                caret_local,
                loading_pulse,
                needs_frame,
            )
        };
        if let Some((index, hover, alpha)) = handle_draw
            && alpha > 0.01
            && let Some(block) = prepaint.layout.block_boxes.get(index)
        {
            let (h_top, h_bottom) = prepaint.layout.handle_band(block);
            let center = point(
                bounds.origin.x - px(BlockMetrics::HANDLE_WIDTH * 0.5 + 3.0),
                bounds.origin.y + (h_top + h_bottom) * 0.5,
            );
            if editor.highlighted_block == Some(index) || hover {
                let mut pill = fill(
                    Bounds::new(center - point(px(7.0), px(9.0)), size(px(14.0), px(18.0))),
                    palette.code_block_background.opacity(alpha),
                );
                pill.corner_radii = Corners::all(px(4.0));
                window.paint_quad(pill);
            }
            paint_handle(
                window,
                center,
                2,
                3,
                if hover {
                    palette.handle_hover.opacity(alpha)
                } else {
                    palette.handle.opacity(alpha)
                },
            );
        }
        let table_drag = editor.block_drag.and_then(|drag| match drag.source {
            Handle::Table(start, handle) => Some((start, Some(handle))),
            Handle::Block(_) => None,
        });
        if preview.is_none()
            && editor.handles_visible()
            && let Some((start, hovered)) = table_drag.or(editor.hovered_table)
            && let Some(table) = prepaint.layout.table_starting_at(start)
        {
            for (row, &(top, bottom)) in table.rows.iter().enumerate().skip(1) {
                let at = bounds.origin
                    + point(px(-BlockMetrics::HANDLE_WIDTH / 2.0), (top + bottom) / 2.0);
                let color = if hovered == Some(TableHandle::Row(row)) {
                    palette.handle_hover
                } else {
                    palette.handle
                };
                paint_handle(window, at, 1, 3, color);
            }
            for (column, &(left, right)) in table.columns.iter().enumerate() {
                let at = bounds.origin
                    + point((left + right) / 2.0, (table.band_top + table.top()) / 2.0);
                let color = if hovered == Some(TableHandle::Column(column)) {
                    palette.handle_hover
                } else {
                    palette.handle
                };
                paint_handle(window, at, 3, 1, color);
            }
        }
        let code_state = (
            copy_draw,
            copied_info,
            editor.hovered_callout,
            editor.hovered_diagram,
            editor.hovered_card,
        );
        let highlighted_block = editor.highlighted_block;
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            prepaint.paint_document(
                bounds,
                PaintPass {
                    preview: preview.as_ref(),
                    floating: false,
                },
                code_state,
                Some(&anim_rc.borrow()),
                loading_pulse,
                diagram_rendering,
                window,
                cx,
            );
            if focused
                && preview.is_none()
                && let (Some(mut caret), Some(local)) = (prepaint.caret.clone(), caret_draw_bounds)
                && blink_alpha > 0.01
            {
                caret.bounds = Bounds::new(bounds.origin + local.origin, local.size);
                caret.background = palette.caret.opacity(blink_alpha).into();
                window.paint_quad(caret);
            }
        });
        if needs_frame {
            let mut anim = anim_rc.borrow_mut();
            if !anim.frame_scheduled {
                anim.frame_scheduled = true;
                let anim_next = anim_rc.clone();
                window.on_next_frame(move |window, _| {
                    anim_next.borrow_mut().frame_scheduled = false;
                    window.refresh();
                });
            }
        } else if let Some(delay) = blink_wake
            && !delay.is_zero()
            && !blink_pending.get()
        {
            blink_pending.set(true);
            window
                .spawn(cx, async move |cx| {
                    cx.background_executor().timer(delay).await;
                    blink_pending.set(false);
                    cx.update(|window, _| window.refresh()).ok();
                })
                .detach();
        }
        if preview.is_none()
            && let Some(index) = highlighted_block
            && let Some(block) = prepaint.layout.block_boxes.get(index)
        {
            let mut highlight = fill(
                Bounds::new(
                    point(
                        bounds.origin.x - px(6.0),
                        bounds.origin.y + block.top - px(2.0),
                    ),
                    size(
                        bounds.size.width + px(12.0),
                        (block.bottom - block.top).max(px(1.0)) + px(4.0),
                    ),
                ),
                palette.selection,
            );
            highlight.corner_radii = Corners::all(px(8.0));
            window.paint_quad(highlight);
        }

        if let Some(preview) = &preview {
            let geometry = preview.geometry.bounds;
            let mut inner = Bounds::new(
                bounds.origin + geometry.origin + preview.offset,
                geometry.size,
            );
            // the handle being dragged travels with the card, so the card reaches over it
            let handle_width = px(BlockMetrics::HANDLE_WIDTH);
            let mut handle: Option<(Point<Pixels>, u8, u8)> = None;
            match preview.source {
                Handle::Block(from) => {
                    if let Some(block) = prepaint.layout.block_boxes.get(from) {
                        let (h_top, h_bottom) = prepaint.layout.handle_band(block);
                        handle = Some((
                            point(
                                bounds.origin.x - handle_width / 2.0,
                                inner.origin.y + (h_top + h_bottom) * 0.5 - block.top,
                            ),
                            2,
                            3,
                        ));
                    }
                    inner.origin.x -= handle_width;
                    inner.size.width += handle_width;
                }
                Handle::Table(_, TableHandle::Row(_)) => {
                    handle = Some((
                        point(
                            bounds.origin.x - handle_width / 2.0,
                            inner.origin.y + inner.size.height / 2.0,
                        ),
                        1,
                        3,
                    ));
                    inner.origin.x -= handle_width;
                    inner.size.width += handle_width;
                }
                Handle::Table(start, TableHandle::Column(_)) => {
                    if let Some(table) = prepaint.layout.table_starting_at(start) {
                        let band = table.top() - table.band_top;
                        handle = Some((
                            point(
                                inner.origin.x + inner.size.width / 2.0,
                                inner.origin.y - band / 2.0,
                            ),
                            3,
                            1,
                        ));
                        inner.origin.y -= band;
                        inner.size.height += band;
                    }
                }
            }
            let card = inner.dilate(px(4.0));
            window.paint_layer(|window| {
                let radii = Corners::all(px(7.0));
                window.paint_drop_shadows(
                    card,
                    radii,
                    &[BoxShadow {
                        color: palette.drag_shadow,
                        offset: point(Pixels::ZERO, px(3.0)),
                        blur_radius: px(10.0),
                        spread_radius: Pixels::ZERO,
                        inset: false,
                    }],
                );
                window.paint_quad(fill(card, palette.drag_background).corner_radii(radii));
                if let Some((center, columns, rows)) = handle {
                    paint_handle(window, center, columns, rows, palette.handle_hover);
                }
                prepaint.paint_document(
                    bounds,
                    PaintPass {
                        preview: Some(preview),
                        floating: true,
                    },
                    (None, None, None, None, None),
                    None,
                    0.0,
                    false,
                    window,
                    cx,
                );
            });
        }

        let layout = prepaint.layout.clone();
        let scroll_y = prepaint.scroll_y;
        self.editor.update(cx, |editor, _| {
            editor.layout = Some(layout);
            editor.last_bounds = Some(bounds);
            editor.reveal_caret = false;
            editor.last_scroll_y = scroll_y;
        });
    }
}

impl Prepaint {
    #[allow(clippy::type_complexity, clippy::too_many_arguments)]
    fn paint_document(
        &self,
        bounds: Bounds<Pixels>,
        pass: PaintPass<'_>,
        (copy_btn, copied, hovered_callout, hovered_diagram, hovered_card): (
            Option<(usize, f32)>,
            Option<(usize, f32)>,
            Option<usize>,
            Option<usize>,
            Option<usize>,
        ),
        anim: Option<&super::EditorAnim>,
        loading_pulse: f32,
        diagram_rendering: bool,
        window: &mut Window,
        cx: &mut gpui::App,
    ) {
        let visible = window.content_mask().bounds;
        let (metrics, palette) = (self.metrics, self.palette);
        let (first, end) = if let Some(preview) = pass.preview.filter(|_| pass.floating) {
            (preview.geometry.first, preview.geometry.last + 1)
        } else {
            (0, self.layout.lines.len())
        };
        let visible_lines = (first..end).filter_map(|index| {
            let line = &self.layout.lines[index];
            let top = bounds.origin.y + line.y + pass.dy(index)?;
            (top + line.height >= visible.top() && top <= visible.bottom())
                .then_some((index, line, top))
        });
        for code_box in &self.layout.code_boxes {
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
            let mut quad = fill(
                Bounds::new(
                    point(bounds.origin.x, top),
                    size(bounds.size.width, bottom - top),
                ),
                palette.code_block_background,
            );
            quad.corner_radii = Corners::all(metrics.code_radius);
            quad.border_widths = Edges::all(px(1.0));
            quad.border_color = palette.code_block_border;
            window.paint_quad(quad);
            if diagram_rendering && self.layout.lines[code_box.first].diagram_block.is_some() {
                let mut sheen = fill(
                    Bounds::new(
                        point(bounds.origin.x, top),
                        size(bounds.size.width, bottom - top),
                    ),
                    palette.caret.opacity(0.02 + 0.04 * loading_pulse),
                );
                sheen.corner_radii = Corners::all(metrics.code_radius);
                window.paint_quad(sheen);
                let mut bar = fill(
                    Bounds::new(
                        point(bounds.origin.x + metrics.code_radius, top + px(0.5)),
                        size(
                            (bounds.size.width - metrics.code_radius * 2.0).max(Pixels::ZERO),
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
                    bounds.origin.x + metrics.code_padding_x,
                    top + metrics.code_padding_y * 0.7,
                );
                shaped
                    .paint(at, size * 1.3, TextAlign::Left, None, window, cx)
                    .ok();
            }
            let copied_progress = copied
                .filter(|&(line, _)| line == code_box.first)
                .map(|(_, p)| p);
            let btn_alpha = copy_btn
                .filter(|&(line, _)| line == code_box.first)
                .map(|(_, a)| a)
                .unwrap_or(0.0);
            if pass.preview.is_none() && (btn_alpha > 0.01 || copied_progress.is_some()) {
                let alpha = if copied_progress.is_some() {
                    btn_alpha.max(1.0)
                } else {
                    btn_alpha
                };
                let mut button = code_box.copy_button(bounds.size.width);
                if self.layout.lines[code_box.first].diagram_block.is_some() {
                    button.origin.x -= px(DIAGRAM_SWITCHER_WIDTH + 6.0);
                }
                let button = Bounds::new(bounds.origin + button.origin, button.size);
                paint_copy_button(window, button, copied_progress, alpha, &palette);
            }
        }
        // callout cards
        for callout in &self.layout.callout_boxes {
            let Some(dy) = pass.dy(callout.first) else {
                continue;
            };
            let (top, bottom) = (
                bounds.origin.y + callout.top + dy,
                bounds.origin.y + callout.bottom + dy,
            );
            if bottom < visible.top() || top > visible.bottom() {
                continue;
            }
            let (accent, bg, border) = super::style::callout_colors(callout.color, palette.dark);
            let card = Bounds::new(
                point(bounds.origin.x, top),
                size(bounds.size.width, (bottom - top).max(px(1.0))),
            );
            let mut box_quad = fill(card, bg);
            box_quad.corner_radii = Corners::all(metrics.callout_radius);
            box_quad.border_widths = Edges::all(px(1.0));
            box_quad.border_color = border;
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

            if !callout.header_revealed {
                let style = window.text_style();
                let font_size = style.font_size.to_pixels(window.rem_size());
                let header_h = (callout.header_bottom - callout.header_top).max(font_size * 1.4);
                let header_y = bounds.origin.y + callout.header_top + dy;
                // emoji / icon on the left
                if let Some(pack_img) = crate::emoji_packs::render_image_for(&callout.icon, cx) {
                    let icon_side = (font_size * 1.15).min(header_h * 0.9);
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
                // bold title in the callout's accent color
                let mut bold_font = style.font();
                bold_font.weight = gpui::FontWeight::SEMIBOLD;
                let title_run = TextRun {
                    len: callout.title.len(),
                    font: bold_font,
                    color: accent,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                let shaped_title = window.text_system().shape_line(
                    SharedString::from(callout.title.clone()),
                    font_size,
                    &[title_run],
                    None,
                );
                shaped_title
                    .paint(
                        point(
                            bounds.origin.x + metrics.callout_padding_x + px(24.0),
                            header_y,
                        ),
                        header_h,
                        TextAlign::Left,
                        None,
                        window,
                        cx,
                    )
                    .ok();
            }
            // fold chevron when foldable
            if let Some(fold_btn) = callout.fold_button(bounds.size.width) {
                let btn = Bounds::new(
                    bounds.origin + fold_btn.origin + point(Pixels::ZERO, dy),
                    fold_btn.size,
                );
                let cx_pt = btn.origin.x + btn.size.width * 0.5;
                let cy_pt = btn.origin.y + btn.size.height * 0.5;
                let mut chev = PathBuilder::stroke(px(1.6));
                if callout.folded {
                    chev.move_to(point(cx_pt - px(2.5), cy_pt - px(4.5)));
                    chev.line_to(point(cx_pt + px(2.5), cy_pt));
                    chev.line_to(point(cx_pt - px(2.5), cy_pt + px(4.5)));
                } else {
                    chev.move_to(point(cx_pt - px(4.5), cy_pt - px(2.5)));
                    chev.line_to(point(cx_pt, cy_pt + px(2.5)));
                    chev.line_to(point(cx_pt + px(4.5), cy_pt - px(2.5)));
                }
                if let Ok(path) = chev.build() {
                    window.paint_path(path, accent);
                }
            }
            // hover style/color button on top-right
            if pass.preview.is_none() && hovered_callout == Some(callout.start) {
                let style_btn = callout.style_button(bounds.size.width);
                let btn = Bounds::new(
                    bounds.origin + style_btn.origin + point(Pixels::ZERO, dy),
                    style_btn.size,
                );
                let mut sq = fill(btn, bg);
                sq.corner_radii = Corners::all(px(6.0));
                sq.border_widths = Edges::all(px(1.0));
                sq.border_color = border;
                window.paint_quad(sq);
                paint_handle(
                    window,
                    point(
                        btn.origin.x + btn.size.width * 0.5,
                        btn.origin.y + btn.size.height * 0.5,
                    ),
                    3,
                    1,
                    accent,
                );
            }
        }
        // quote bars and rules
        for (line, top) in visible_lines.clone().map(|(_, line, top)| (line, top)) {
            for depth in 0..line.quote {
                let x = bounds.origin.x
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
                let y = top + (line.height - metrics.rule_thickness) * 0.5;
                window.paint_quad(fill(
                    Bounds::new(
                        point(bounds.origin.x, y),
                        size(bounds.size.width, metrics.rule_thickness),
                    ),
                    palette.rule,
                ));
            }
        }
        // Paint each visible cell at its column's translated position.
        for (index, line, top) in visible_lines.clone() {
            let Some(table) = &line.table else { continue };
            if table.delimiter {
                continue;
            }
            let top = top + line.table_handle_band;
            let row_height = line.height - line.table_handle_band;
            let first_row =
                table.header || index == 0 || self.layout.lines[index - 1].table.is_none();
            let mut left = bounds.origin.x;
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
                        cell.width,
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
                    line.wrap_width,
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
            if let Some(slot) = &line.image {
                let top = top + line.pad_top;
                let image_bounds = Bounds::new(
                    point(bounds.origin.x + line.x + px(super::image::INSET), top),
                    size(slot.width, slot.height),
                );
                let picture = line.diagram_start.is_none();
                let radii = Corners::all(px(if picture { 4.0 } else { 0.0 }));
                if picture {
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
                if picture {
                    window.paint_quad(quad(
                        image_bounds,
                        radii,
                        hsla(0.0, 0.0, 0.0, 0.0),
                        Edges::all(px(1.0)),
                        self.palette.image_border,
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
                    point(bounds.origin.x + px(super::image::INSET), preview_top),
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
        // Diagram/math view mode switchers (Source | Both | Rendered).
        if pass.preview.is_none() {
            let text_color = window.text_style().color;
            for dbox in &self.layout.diagram_boxes {
                let Some(dy) = pass.dy(dbox.first) else {
                    continue;
                };
                let (top, bottom) = (
                    bounds.origin.y + dbox.top + dy,
                    bounds.origin.y + dbox.bottom + dy,
                );
                if bottom < visible.top() || top > visible.bottom() {
                    continue;
                }
                if hovered_diagram == Some(dbox.start) || dbox.mode != DiagramView::Rendered {
                    let local = dbox.switcher_bounds(bounds.size.width);
                    let bar = Bounds::new(
                        point(
                            bounds.origin.x + local.origin.x,
                            bounds.origin.y + local.origin.y + dy,
                        ),
                        local.size,
                    );
                    paint_diagram_switcher(window, bar, dbox.mode, &self.palette, text_color, cx);
                }
            }
        }
        // Rendered link cards (` ```card ` fenced blocks).
        {
            let text_color = window.text_style().color;
            for cbox in &self.layout.card_boxes {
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
                if let Some(slot) = &self.layout.lines[cbox.line].card {
                    let selected = self.selected_card == Some(cbox.start);
                    let is_hovered = pass.preview.is_none() && hovered_card == Some(cbox.start);
                    super::card_paint::paint_card(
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
                    if is_hovered {
                        let bar = super::card_paint::window_action_bar(
                            cbox,
                            point(bounds.origin.x, bounds.origin.y + dy),
                        );
                        super::card_paint::paint_card_actions(
                            window,
                            bar,
                            &self.font,
                            &self.palette,
                            text_color,
                            cx,
                        );
                    }
                }
            }
        }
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
            if let Some(gutter) = &line.gutter {
                let x = bounds.origin.x + line.x - gutter.width() - metrics.gutter_width * 0.2;
                gutter
                    .paint(
                        point(x, top),
                        line.line_height,
                        TextAlign::Left,
                        None,
                        window,
                        cx,
                    )
                    .ok();
            }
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
fn parse_highlight_sample(sample: &str) -> (String, Vec<Range<usize>>) {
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

#[cfg(test)]
mod highlight_preview_tests {
    use super::parse_highlight_sample;

    #[test]
    fn parses_multiple_highlight_spans() {
        let (text, ranges) = parse_highlight_sample("Use ==highlighted== and ==key== words.");
        assert_eq!(text, "Use highlighted and key words.");
        assert_eq!(ranges.len(), 2);
        assert_eq!(&text[ranges[0].clone()], "highlighted");
        assert_eq!(&text[ranges[1].clone()], "key");
    }

    #[test]
    fn parses_utf8_highlight_spans() {
        let (text, ranges) =
            parse_highlight_sample("在笔记中使用 ==高亮文字== 来突出显示 ==关键信息==。");
        assert_eq!(text, "在笔记中使用 高亮文字 来突出显示 关键信息。");
        assert_eq!(ranges.len(), 2);
        assert_eq!(&text[ranges[0].clone()], "高亮文字");
        assert_eq!(&text[ranges[1].clone()], "关键信息");
    }

    #[test]
    fn preserves_unclosed_delimiters() {
        let (text, ranges) = parse_highlight_sample("Plain ==unclosed");
        assert_eq!(text, "Plain ==unclosed");
        assert!(ranges.is_empty());
    }
}
