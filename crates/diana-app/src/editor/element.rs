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
    block_anim::{DeletePreview, DropSettlePreview, FoldPreview, SpawnPreview},
    block_controls::Controls,
    drag::{DragMotion, card_offset},
    image::{self, ImageState, ImageStore},
    layout::{
        DragGeometry, EditorLayout, LayoutCache, LayoutInput, LineLayout, TextSetup, Visible,
    },
    style::{BlockMetrics, HighlightColor, HighlightStyle, ListStyle, Palette, run_for},
};

pub(super) const BLOCK_DRAG_SCALE: f32 = 0.80;
pub(super) const BLOCK_DRAG_OPACITY: f32 = 0.78;
const MAX_BLOCK_DRAG_CARD_HEIGHT: Pixels = px(180.0);
const CALLOUT_DRAG_EXPAND_HEIGHT: Pixels = px(24.0);

/// Window-coordinate top-left origin of the 0.80x scaled floating drag card for a block drag.
pub(super) fn block_drag_card_origin(mouse: Point<Pixels>, grab: Point<Pixels>) -> Point<Pixels> {
    let clamped_grab_y = grab.y.clamp(
        px(0.0),
        (MAX_BLOCK_DRAG_CARD_HEIGHT / BLOCK_DRAG_SCALE - px(16.0)).max(px(12.0)),
    );
    point(
        mouse.x - grab.x * BLOCK_DRAG_SCALE,
        mouse.y - clamped_grab_y * BLOCK_DRAG_SCALE,
    )
}

/// Cached 0.80x scaled translucent snapshot of the currently dragged block.
pub(crate) struct DragCardSnapshot {
    key: (u64, usize, u32, ListStyle),
    layout: Rc<EditorLayout>,
    metrics: BlockMetrics,
    palette: Palette,
    width: Pixels,
    height: Pixels,
}

#[allow(clippy::too_many_arguments)]
fn drag_card_for(
    entity: &Entity<Editor>,
    layout: &EditorLayout,
    from: usize,
    editor_width: Pixels,
    setup: &TextSetup,
    window: &mut Window,
    cx: &mut gpui::App,
) -> Option<Rc<DragCardSnapshot>> {
    let width_bits = f32::from(editor_width).to_bits();
    let (key, snippet, live, images_rc, cards_rc) = {
        let editor = entity.read(cx);
        let key = (
            editor.version,
            from,
            width_bits,
            setup.typography.list_style,
        );
        if let Some(cached) = editor.drag_card.borrow().as_ref()
            && cached.key == key
        {
            return Some(cached.clone());
        }
        let (first_line, last_line, _, _) = layout.block_visual_span(from)?;
        let text = editor.doc.text();
        let start_byte = layout.lines.get(first_line)?.start;
        let last = layout.lines.get(last_line)?;
        let end_byte = (last.start + last.len).min(text.len());
        let raw_slice = &text[start_byte..end_byte];
        let block = layout.block_boxes.get(from)?;
        let snippet = if layout.enclosing_callout(block).is_some() {
            raw_slice
                .split('\n')
                .map(|line| {
                    let trimmed = line.trim_start_matches([' ', '\t']);
                    if let Some(rest) = trimmed.strip_prefix('>') {
                        rest.strip_prefix(' ').unwrap_or(rest)
                    } else {
                        line
                    }
                })
                .collect::<Vec<_>>()
                .join("\n")
        } else {
            raw_slice.to_owned()
        };
        (
            key,
            snippet,
            editor.live,
            editor.images.clone(),
            editor.cards.clone(),
        )
    };
    let spans = if live {
        diana_core::markdown::parse(&snippet)
    } else {
        Vec::new()
    };
    let blocks = if live {
        diana_core::block_edit::blocks(&snippet, &spans)
    } else {
        Vec::new()
    };
    let scaled_font_size = setup.font_size * BLOCK_DRAG_SCALE;
    let scaled_palette = setup.palette.with_opacity(BLOCK_DRAG_OPACITY);
    let scaled_setup = TextSetup {
        font: setup.font.clone(),
        mono_font: setup.mono_font.clone(),
        font_size: scaled_font_size,
        line_height: setup.line_height * BLOCK_DRAG_SCALE,
        color: setup.color.opacity(BLOCK_DRAG_OPACITY),
        palette: scaled_palette,
        typography: setup.typography,
        emoji_pack_key: setup.emoji_pack_key,
    };
    let scaled_width = (editor_width * BLOCK_DRAG_SCALE).max(px(80.0));
    let scaled_metrics = BlockMetrics::with_typography(scaled_font_size, &setup.typography);
    let empty_folds = std::collections::HashMap::new();
    let empty_views = std::collections::HashMap::new();
    let empty_editing = std::collections::HashSet::new();
    let empty_diagrams = crate::diagram::Diagrams::default();
    let images = images_rc.borrow();
    let cards = cards_rc.borrow();
    let input = LayoutInput {
        text: &snippet,
        version: 1,
        spans: live.then_some(spans.as_slice()),
        blocks: &blocks,
        selection: usize::MAX..usize::MAX,
        marked: None,
        width: scaled_width,
        setup: &scaled_setup,
        reveal: 0,
        delete_hints: vec![],
        images: Some(&images),
        diagrams: &empty_diagrams,
        callout_folds: &empty_folds,
        callout_fold_rev: 0,
        diagram_views: &empty_views,
        diagram_view_rev: 0,
        cards: &cards,
        card_editing: &empty_editing,
        card_edit_rev: 0,
        visible: (Pixels::ZERO, MAX_BLOCK_DRAG_CARD_HEIGHT + px(40.0)),
        force: &[],
    };
    let snap_layout = LayoutCache::default().layout(&input, window, cx);
    let height = snap_layout.total_height.max(scaled_setup.line_height);
    let snap = Rc::new(DragCardSnapshot {
        key,
        layout: snap_layout,
        metrics: scaled_metrics,
        palette: scaled_palette,
        width: scaled_width,
        height,
    });
    *entity.read(cx).drag_card.borrow_mut() = Some(snap.clone());
    Some(snap)
}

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
    /// Whether smooth caret-follow scrolling needs another animation frame.
    scroll_animating: bool,
    /// Cached 0.80x scaled drag card snapshot while dragging a block.
    drag_card: Option<Rc<DragCardSnapshot>>,
    metrics: BlockMetrics,
    palette: Palette,
    doc_text: SharedString,
    controls: Controls,
}

/// A snapshot of the drag's transforms. The layout remains the hit-test geometry.
struct DragPreview<'a> {
    layout: &'a EditorLayout,
    motion: Rc<DragMotion>,
    source: Handle,
    target: Option<diana_core::block_edit::DropTarget>,
    grab: Point<Pixels>,
    mouse: Point<Pixels>,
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
            target: drag.target,
            grab: drag.grab,
            mouse: editor.last_mouse,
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
        if matches!(self.source, Handle::Block(_)) {
            return if floating {
                self.source_line(line).then_some(self.offset.y)
            } else {
                // Keep the document stationary during block drags so hit-testing and the drop
                // indicator stay 1:1 with the visual layout.
                Some(Pixels::ZERO)
            };
        }
        if self.source_line(line) {
            return floating.then_some(self.offset.y);
        }
        if floating {
            return None;
        }
        let item = match self.source {
            Handle::Block(_) => None,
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
struct LiftPass {
    first: usize,
    last: usize,
    dy: Pixels,
    /// Elevated card for a child block inside a callout, painted after callout backgrounds.
    inner_card: Option<(Bounds<Pixels>, f32)>,
}

#[derive(Clone, Copy)]
struct PaintPass<'a> {
    preview: Option<&'a DragPreview<'a>>,
    floating: bool,
    spawn: Option<&'a SpawnPreview>,
    spawn_pass: bool,
    fold: Option<&'a FoldPreview>,
    delete: Option<&'a DeletePreview>,
    delete_pass: bool,
    /// Lifted block range and vertical offset on selection.
    lift: Option<LiftPass>,
    /// Smooth callout expansion during a block drag: `(callout_start_byte, shift_from_line, dy)`.
    callout_expand: Option<(usize, usize, Pixels)>,
    /// Post-drop settle-in & neighbor FLIP animation.
    drop_settle: Option<&'a DropSettlePreview>,
    drop_settle_pass: bool,
    /// Optional scaled metrics/palette override (used by the 0.80x floating drag card).
    metrics: Option<BlockMetrics>,
    palette: Option<Palette>,
    layout: &'a EditorLayout,
}

impl PaintPass<'_> {
    fn dy(self, line: usize) -> Option<Pixels> {
        let base = if let Some(preview) = self.preview {
            preview.line_shift(line, self.floating)?
        } else if let Some(spawn) = self.spawn {
            spawn.line_shift(line, self.spawn_pass)?
        } else if let Some(fold) = self.fold {
            fold.line_shift(line)?
        } else if let Some(delete) = self.delete {
            delete.line_shift(line, self.delete_pass)?
        } else if let Some(settle) = self.drop_settle {
            settle.line_shift(line, self.drop_settle_pass)?
        } else if let Some(lift) = self.lift
            && line >= lift.first
            && line <= lift.last
        {
            lift.dy
        } else {
            Pixels::ZERO
        };
        let expand = if !self.floating
            && let Some((_, shift_from, dy)) = self.callout_expand
            && line >= shift_from
        {
            dy
        } else {
            Pixels::ZERO
        };
        Some(base + expand)
    }

    fn dx(self, line: usize, column: usize) -> Option<Pixels> {
        self.preview.map_or(Some(Pixels::ZERO), |preview| {
            preview.column_shift(line, column, self.floating)
        })
    }

    fn highlight(self, quad: &PaintQuad, origin: Point<Pixels>) -> Option<PaintQuad> {
        if self.preview.is_none()
            && self.spawn.is_none()
            && self.fold.is_none()
            && self.delete.is_none()
            && self.lift.is_none()
        {
            return Some(quad.clone());
        }
        if self.delete_pass {
            return None;
        }
        let local = quad.bounds.origin - origin;
        let line = self.layout.line_for_y(local.y)?;
        let y = self.dy(line)?;
        let x = if let Some(table) = &self.layout.lines[line].table {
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
fn paint_lift_card(window: &mut Window, card: Bounds<Pixels>, t: f32, palette: &Palette) {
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
/// Vertical spotlight band `(top, bottom)` in editor-local coordinates covering the active block
/// (or the blocks spanned by a multi-block selection), with boundaries placed at the exact
/// midpoint of the whitespace gap between adjacent blocks/lines so no glyphs are ever clipped.
fn focus_band(layout: &EditorLayout, selection: diana_core::Selection) -> Option<(Pixels, Pixels)> {
    let range = selection.range();
    let first_line = layout.line_for_index(range.start)?;
    let last_line = layout.line_for_index(range.end).unwrap_or(first_line);
    let (lo, hi) = (first_line.min(last_line), first_line.max(last_line));

    let start_block = layout
        .block_boxes
        .iter()
        .find(|b| b.first <= lo && lo <= b.last);
    let end_block = layout
        .block_boxes
        .iter()
        .find(|b| b.first <= hi && hi <= b.last);

    let lo_line = start_block.map_or(lo, |b| b.first);
    let hi_line = end_block.map_or(hi, |b| b.last);
    let cur_top = start_block.map_or_else(|| layout.lines[lo].y, |b| b.top);
    let cur_bottom = end_block.map_or_else(
        || layout.lines[hi].y + layout.lines[hi].height,
        |b| b.bottom,
    );

    let band_top = if lo_line > 0 {
        let prev_line = lo_line - 1;
        let prev_bottom = layout
            .block_boxes
            .iter()
            .find(|b| b.first <= prev_line && prev_line <= b.last)
            .map(|b| b.bottom)
            .unwrap_or_else(|| layout.lines[prev_line].y + layout.lines[prev_line].height);
        ((prev_bottom + cur_top) * 0.5)
            .min(cur_top)
            .max(Pixels::ZERO)
    } else {
        (cur_top - px(6.0)).max(Pixels::ZERO)
    };

    let band_bottom = if hi_line + 1 < layout.lines.len() {
        let next_line = hi_line + 1;
        let next_top = layout
            .block_boxes
            .iter()
            .find(|b| b.first <= next_line && next_line <= b.last)
            .map(|b| b.top)
            .unwrap_or_else(|| layout.lines[next_line].y);
        ((cur_bottom + next_top) * 0.5).max(cur_bottom)
    } else {
        cur_bottom + px(6.0)
    };

    Some((band_top, band_bottom))
}

/// Paints crisp tinted veils and optional 1 px divider lines above and below the focused block
/// band so unfocused content recedes cleanly without clipping adjacent lines.
fn paint_focus_dim(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    band_top: Pixels,
    band_bottom: Pixels,
    alpha: f32,
    cfg: super::TypewriterDim,
    palette: &Palette,
) {
    let visible = window.content_mask().bounds;
    let dim_op = cfg.dim_opacity * alpha;
    let shade_op = if palette.dark {
        (cfg.shade_opacity * 3.2).min(0.45) * alpha
    } else {
        cfg.shade_opacity * alpha
    };
    if dim_op <= 0.005 && shade_op <= 0.002 && !cfg.divider {
        return;
    }
    let shade_color = if palette.dark {
        gpui::black().opacity(shade_op)
    } else {
        gpui::hsla(0.61, 0.25, 0.12, shade_op)
    };
    let top_win = bounds.origin.y + band_top;
    let bot_win = bounds.origin.y + band_bottom;
    let x = visible.origin.x;
    let w = visible.size.width;

    if top_win > visible.top() {
        let h = (top_win - visible.top()).min(visible.size.height);
        if h > Pixels::ZERO {
            let rect = Bounds::new(point(x, visible.top()), size(w, h));
            if dim_op > 0.005 {
                window.paint_quad(fill(rect, palette.background.opacity(dim_op)));
            }
            if shade_op > 0.002 {
                window.paint_quad(fill(rect, shade_color));
            }
        }
    }

    if bot_win < visible.bottom() {
        let y0 = bot_win.max(visible.top());
        let h = visible.bottom() - y0;
        if h > Pixels::ZERO {
            let rect = Bounds::new(point(x, y0), size(w, h));
            if dim_op > 0.005 {
                window.paint_quad(fill(rect, palette.background.opacity(dim_op)));
            }
            if shade_op > 0.002 {
                window.paint_quad(fill(rect, shade_color));
            }
        }
    }

    if cfg.divider && alpha > 0.01 {
        let line_color = palette.rule.opacity(0.65 * alpha);
        if top_win >= visible.top() && top_win <= visible.bottom() {
            window.paint_quad(fill(
                Bounds::new(point(x, top_win), size(w, px(1.0))),
                line_color,
            ));
        }
        if bot_win >= visible.top() && bot_win <= visible.bottom() {
            window.paint_quad(fill(
                Bounds::new(point(x, bot_win), size(w, px(1.0))),
                line_color,
            ));
        }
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

/// Paints rounded pill backgrounds behind inline `` `code` `` spans.
fn paint_line_inline_code(
    window: &mut Window,
    display: &LineDisplay,
    shaped: &WrappedLine,
    origin: Point<Pixels>,
    line_height: Pixels,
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
    for range in ranges {
        for (start, width) in inline_code_segments(shaped, range, lh) {
            paint_pill(window, origin.x + start.x, origin.y + start.y, width);
        }
    }
}

/// Intersect the code's byte range with each shaped row. At a wrap, the same
/// byte offset ends the preceding row and begins the next.
fn inline_code_segments(
    shaped: &WrappedLine,
    range: Range<usize>,
    line_height: Pixels,
) -> impl Iterator<Item = (Point<Pixels>, Pixels)> + '_ {
    let layout = &shaped.unwrapped_layout;
    let boundaries = shaped.wrap_boundaries();
    let index_at = |boundary: &gpui::WrapBoundary| {
        layout.runs[boundary.run_ix].glyphs[boundary.glyph_ix].index
    };
    let first_row = boundaries.partition_point(|boundary| index_at(boundary) <= range.start);
    let mut row_start = first_row
        .checked_sub(1)
        .map_or(0, |row| index_at(&boundaries[row]));
    boundaries[first_row..]
        .iter()
        .map(index_at)
        .chain([shaped.len()])
        .enumerate()
        .map_while(move |(row, row_end)| {
            if row_start >= range.end {
                return None;
            }
            let start = range.start.max(row_start);
            let end = range.end.min(row_end);
            let row_x = layout.x_for_index(row_start);
            row_start = row_end;
            let left = layout.x_for_index(start);
            let right = layout.x_for_index(end);
            Some((right > left).then_some((
                point(left - row_x, line_height * (first_row + row)),
                right - left,
            )))
        })
        .flatten()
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

fn diamond_radius(indent: u8, em: Pixels) -> Pixels {
    em * if indent <= 2 { 0.32 } else { 0.21 }
}

pub(crate) fn paint_list_diamond(
    center: Point<Pixels>,
    indent: u8,
    em: Pixels,
    color: gpui::Hsla,
    window: &mut Window,
) {
    let hollow = indent == 2;
    let radius = diamond_radius(indent, em) - if hollow { px(0.5) } else { Pixels::ZERO };
    let mut diamond = if hollow {
        PathBuilder::stroke(px(1.0))
    } else {
        PathBuilder::fill()
    };
    diamond.move_to(point(center.x, center.y - radius));
    diamond.line_to(point(center.x + radius, center.y));
    diamond.line_to(point(center.x, center.y + radius));
    diamond.line_to(point(center.x - radius, center.y));
    diamond.close();
    if let Ok(path) = diamond.build() {
        window.paint_path(path, color);
    }
}

fn paint_list_marker(
    line: &LineLayout,
    origin: Point<Pixels>,
    metrics: &BlockMetrics,
    palette: &Palette,
    window: &mut Window,
    cx: &mut gpui::App,
) {
    if metrics.list_style != ListStyle::Classic
        && let Some(indent) = line.diamond_indent()
        && line.shaped.is_some()
    {
        paint_list_diamond(
            point(
                origin.x + line.x - metrics.gutter_width * 0.4,
                origin.y + line.line_height * 0.5,
            ),
            indent,
            metrics.gutter_width * 0.5,
            palette.marker,
            window,
        );
    } else if let Some(gutter) = &line.gutter {
        let x = origin.x + line.x - gutter.width() - metrics.gutter_width * 0.2;
        gutter
            .paint(
                point(x, origin.y),
                line.line_height,
                TextAlign::Left,
                None,
                window,
                cx,
            )
            .ok();
    }
}

fn paint_list_guides(
    layout: &EditorLayout,
    origin: Point<Pixels>,
    metrics: &BlockMetrics,
    palette: &Palette,
    dy: impl Fn(usize) -> Option<Pixels>,
    window: &mut Window,
) {
    let visible = window.content_mask().bounds;
    let em = metrics.gutter_width * 0.5;
    for guide in &layout.list_guides {
        let (Some(first_dy), Some(last_dy)) = (dy(guide.first), dy(guide.last)) else {
            continue;
        };
        let first = &layout.lines[guide.first];
        let last = &layout.lines[guide.last];
        let Some(indent) = first.diamond_indent() else {
            continue;
        };
        let radius = diamond_radius(indent, em);
        let top =
            (origin.y + first.y + first_dy + first.pad_top + first.line_height * 0.5 + radius)
                .max(visible.top());
        let end = if guide.ends_at_marker {
            last.pad_top + last.line_height * 0.5 - radius
        } else {
            last.height - last.pad_bottom
        };
        let bottom = (origin.y + last.y + last_dy + end).min(visible.bottom());
        if bottom > top {
            let x = origin.x + first.x - metrics.gutter_width * 0.4;
            window.paint_quad(fill(
                Bounds::new(point(x - px(0.5), top), size(px(1.0), bottom - top)),
                palette.marker.opacity(0.4),
            ));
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
        delete_hints: [true, false]
            .into_iter()
            .filter_map(|back| editor.delete_pair(back, cx))
            .flat_map(|p| [p.open, p.close])
            .collect(),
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

        let mut scroll_animating = false;
        // after a jump: bring the caret's line to the top of the view, once the layout agrees
        if editor.align_top.get() > 0
            && let Some(scroll) = &editor.scroll
        {
            editor.anim.borrow_mut().caret_scroll.cancel();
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
        // smoothly glide the outer scroll container to keep the caret in a comfortable band
        } else if let Some(scroll) = &editor.scroll
            && (editor.reveal_caret || editor.anim.borrow().caret_scroll.is_active())
        {
            let view = scroll.bounds();
            let typewriter = cx
                .try_global::<super::TypewriterMode>()
                .is_some_and(|t| t.0)
                && editor.drag.is_none();
            let step = editor.anim.borrow_mut().caret_scroll.advance(
                editor.reveal_caret,
                super::scroll::ScrollFrame {
                    view_top: view.top(),
                    view_bottom: view.bottom(),
                    caret_top: bounds.origin.y + head_at.y,
                    caret_height,
                    current_y: scroll.offset().y,
                    max_scroll_y: scroll.max_offset().y,
                    typewriter,
                },
                Instant::now(),
            );
            if let Some(next_y) = step.next_y {
                let mut offset = scroll.offset();
                offset.y = next_y;
                scroll.set_offset(offset);
                if !step.needs_frame {
                    window.refresh();
                }
            }
            scroll_animating = step.needs_frame;
        } else if !editor.reveal_caret
            && editor.align_top.get() == 0
            && (scroll_y - editor.last_scroll_y).abs() > px(1.0)
        {
            // Scrollbar drag or other external scroll: gently fade out the typewriter focus veil.
            editor.anim.borrow_mut().focus_dim.yield_to_browse();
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
        let drag_block_from = self
            .editor
            .read(cx)
            .block_drag
            .filter(|d| d.active)
            .and_then(|d| match d.source {
                Handle::Block(from) => Some(from),
                Handle::Table(..) => None,
            });
        let drag_card = drag_block_from.and_then(|from| {
            drag_card_for(
                &self.editor,
                &layout,
                from,
                bounds.size.width,
                &setup,
                window,
                cx,
            )
        });
        let doc_text = if crate::emoji_packs::active_id(cx).is_some() {
            SharedString::from(self.editor.read(cx).doc.text().to_owned())
        } else {
            SharedString::default()
        };
        let mut controls = Controls::new(self.editor.read(cx), &layout, bounds, metrics, window);
        controls.prepaint(palette, window, cx);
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
            scroll_animating,
            drag_card,
            metrics,
            palette,
            doc_text,
            controls,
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
        let smooth_caret_on = cx.try_global::<super::SmoothCaret>().is_none_or(|s| s.0);
        let focus_dim_cfg = cx
            .try_global::<super::TypewriterDim>()
            .copied()
            .unwrap_or_default();
        let focus_dim_enabled = preview.is_none()
            && editor.search_matches.is_empty()
            && cx
                .try_global::<super::TypewriterMode>()
                .is_some_and(|t| t.0)
            && focus_dim_cfg.enabled;
        let focus_target_band = focus_dim_enabled
            .then(|| focus_band(&prepaint.layout, editor.doc.selection()))
            .flatten();
        let block_anim_style = cx
            .try_global::<super::BlockAnim>()
            .map_or_else(super::BlockAnimStyle::default, |b| b.0);
        let live_mode = editor.live;
        let caret_head = editor.doc.selection().head;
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
        let highlighted_block = editor.highlighted_block;
        let anim_rc = editor.anim.clone();
        let now = std::time::Instant::now();
        let callout_expand_target = preview
            .as_ref()
            .filter(|p| matches!(p.source, Handle::Block(_)))
            .and_then(|p| p.target)
            .and_then(|t| prepaint.layout.callout_expand_anchor(t));
        let (
            handle_draw,
            block_lift_draw,
            caret_draw_bounds,
            loading_pulse,
            spawn_preview,
            fold_preview,
            delete_preview,
            callout_expand_draw,
            drop_settle_preview,
            jump_flash_draw,
            edit_flash_draw,
            focus_dim_draw,
            needs_frame,
        ) = {
            let mut anim = anim_rc.borrow_mut();
            let dt = anim.last_frame.map_or(1.0 / 60.0, |last| {
                now.duration_since(last).as_secs_f32().clamp(0.001, 0.05)
            });
            if preview.is_some() || !live_mode || block_anim_style == super::BlockAnimStyle::Off {
                anim.block_spawn = None;
                anim.block_delete = None;
            }
            if preview.is_some() || !live_mode {
                anim.callout_fold = None;
            }
            if preview.is_some() {
                anim.block_drop = None;
            }
            // Smooth callout expansion while dragging a block inside a callout (120ms in, 110ms out).
            let callout_expand_moving = match (callout_expand_target, anim.callout_drag_expand) {
                (Some((start, shift_from)), Some((cur_start, _, p))) if cur_start == start => {
                    let next = (p + dt / 0.12).min(1.0);
                    anim.callout_drag_expand = Some((start, shift_from, next));
                    next < 1.0
                }
                (Some((start, shift_from)), _) => {
                    let next = (dt / 0.12).min(1.0);
                    anim.callout_drag_expand = Some((start, shift_from, next));
                    true
                }
                (None, Some((cur_start, cur_shift, p))) => {
                    let next = (p - dt / 0.11).max(0.0);
                    if next <= 0.001 {
                        anim.callout_drag_expand = None;
                        false
                    } else {
                        anim.callout_drag_expand = Some((cur_start, cur_shift, next));
                        true
                    }
                }
                (None, None) => false,
            };
            let callout_expand_draw =
                anim.callout_drag_expand.and_then(|(start, shift_from, p)| {
                    let s = p * p * (3.0 - 2.0 * p);
                    let dy = CALLOUT_DRAG_EXPAND_HEIGHT * s;
                    (dy > px(0.25)).then_some((start, shift_from, dy))
                });
            let (drop_settle_preview, drop_settle_moving) =
                if let Some(drop_anim) = anim.block_drop.as_mut() {
                    let (p, moving) =
                        drop_anim.step(dt, &prepaint.layout, editor.doc.text(), bounds.origin);
                    if !moving {
                        anim.block_drop = None;
                    }
                    (p, moving)
                } else {
                    (None, false)
                };
            let (spawn_preview, spawn_moving) = if let Some(mut spawn) = anim.block_spawn {
                if spawn.advance_frame(dt) {
                    if let Some(resolved) =
                        SpawnPreview::resolve(&mut spawn, &prepaint.layout, &prepaint.metrics)
                    {
                        anim.block_spawn = Some(spawn);
                        (Some(resolved), true)
                    } else {
                        anim.block_spawn = None;
                        (None, false)
                    }
                } else {
                    anim.block_spawn = None;
                    (None, false)
                }
            } else {
                (None, false)
            };
            let (fold_preview, fold_moving) = if spawn_preview.is_none()
                && let Some(mut fold) = anim.callout_fold.take()
            {
                if fold.advance_frame(dt) {
                    if let Some(resolved) = FoldPreview::resolve(&fold, &prepaint.layout) {
                        anim.callout_fold = Some(fold);
                        (Some(resolved), true)
                    } else {
                        (None, false)
                    }
                } else {
                    (None, false)
                }
            } else {
                (None, false)
            };
            let (delete_preview, delete_moving) = if spawn_preview.is_none()
                && fold_preview.is_none()
                && let Some(mut delete) = anim.block_delete.take()
            {
                if delete.advance_frame(dt) {
                    if let Some(resolved) = DeletePreview::resolve(&mut delete, &prepaint.layout) {
                        anim.block_delete = Some(delete);
                        (Some(resolved), true)
                    } else {
                        (None, false)
                    }
                } else {
                    (None, false)
                }
            } else {
                (None, false)
            };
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
            // Selected block paper-lift transition (160ms up, 150ms settle back down)
            let lift_target = if preview.is_none() {
                highlighted_block
            } else {
                None
            };
            let block_lift_moving = if preview.is_some() {
                anim.block_lift = None;
                false
            } else {
                match (lift_target, anim.block_lift) {
                    (Some(idx), Some((prev_idx, p))) if prev_idx == idx => {
                        let next = (p + dt / 0.16).min(1.0);
                        anim.block_lift = Some((idx, next));
                        next < 1.0
                    }
                    (Some(idx), _) => {
                        let next = (dt / 0.16).min(1.0);
                        anim.block_lift = Some((idx, next));
                        next < 1.0
                    }
                    (None, Some((prev_idx, p))) => {
                        let next = p - dt / 0.15;
                        if next <= 0.0 {
                            anim.block_lift = None;
                            false
                        } else {
                            anim.block_lift = Some((prev_idx, next));
                            true
                        }
                    }
                    (None, None) => false,
                }
            };
            // Symmetric smoothstep so both lifting up and settling back down land softly.
            let block_lift_draw = anim.block_lift.map(|(idx, p)| {
                let p = p.clamp(0.0, 1.0);
                (idx, p * p * (3.0 - 2.0 * p))
            });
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
                let mut target = Bounds::new(
                    target_quad.bounds.origin - bounds.origin,
                    target_quad.bounds.size,
                );
                if let Some(sp) = &spawn_preview
                    && let Some(caret_line) = prepaint.layout.line_for_index(caret_head)
                {
                    target.origin.y += sp.caret_dy(caret_line);
                } else if let Some(fp) = &fold_preview
                    && let Some(caret_line) = prepaint.layout.line_for_index(caret_head)
                {
                    target.origin.y += fp.caret_dy(caret_line);
                } else if let Some(dp) = &delete_preview
                    && let Some(caret_line) = prepaint.layout.line_for_index(caret_head)
                {
                    target.origin.y += dp.caret_dy(caret_line);
                }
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
            let blink_fading = blink_wake == Some(std::time::Duration::ZERO);
            let loading_pulse = if any_loading {
                let epoch = *anim.loading_epoch.get_or_insert(now);
                let elapsed = now.duration_since(epoch).as_secs_f32();
                0.5 * (1.0 - (elapsed * std::f32::consts::PI * 1.4).cos())
            } else {
                anim.loading_epoch = None;
                0.0
            };
            let (jump_flash_draw, flash_moving) = if let Some(flash) = anim.jump_flash {
                if let Some(alpha) = flash.alpha(now) {
                    (Some((flash.line, alpha)), true)
                } else {
                    anim.jump_flash = None;
                    (None, false)
                }
            } else {
                (None, false)
            };
            let (edit_flash_draw, edit_flash_moving) = if let Some(flash) = anim.edit_flash.clone()
            {
                if let Some(alpha) = flash.alpha(now) {
                    (Some((flash.range, alpha)), true)
                } else {
                    anim.edit_flash = None;
                    (None, false)
                }
            } else {
                (None, false)
            };
            let (focus_dim_draw, focus_dim_moving) =
                anim.focus_dim
                    .step(focus_dim_enabled, focus_target_band, dt);
            let needs_frame = handle_moving
                || block_lift_moving
                || checkbox_moving
                || caret_moving
                || blink_fading
                || any_loading
                || spawn_moving
                || fold_moving
                || delete_moving
                || callout_expand_moving
                || drop_settle_moving
                || flash_moving
                || edit_flash_moving
                || focus_dim_moving
                || prepaint.scroll_animating;
            anim.last_frame = if needs_frame { Some(now) } else { None };
            (
                anim.handle,
                block_lift_draw,
                caret_local,
                loading_pulse,
                spawn_preview,
                fold_preview,
                delete_preview,
                callout_expand_draw,
                drop_settle_preview,
                jump_flash_draw,
                edit_flash_draw,
                focus_dim_draw,
                needs_frame,
            )
        };
        if let Some((index, hover, alpha)) = handle_draw
            && alpha > 0.01
            && let Some(block) = prepaint.layout.block_boxes.get(index)
        {
            let (h_top, h_bottom) = prepaint.layout.handle_band(block);
            let handle_lift_dy = block_lift_draw
                .filter(|&(lift_idx, _)| lift_idx == index)
                .map_or(Pixels::ZERO, |(_, t)| -px(2.0 * t));
            let center = point(
                bounds.origin.x - px(BlockMetrics::HANDLE_WIDTH * 0.5 + 3.0),
                bounds.origin.y + (h_top + h_bottom) * 0.5 + handle_lift_dy,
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
        let hovered_card = editor.hovered_card;
        let block_lift_pass = block_lift_draw.and_then(|(index, t)| {
            if preview.is_some() || t <= 0.005 {
                return None;
            }
            let block = prepaint.layout.block_boxes.get(index)?;
            let (first, last, top, bottom) = prepaint.layout.block_visual_span(block.index)?;
            let lift_dy = -px(2.0 * t);
            if prepaint.layout.enclosing_callout(block).is_some() {
                let left_inset = (prepaint.metrics.callout_padding_x - px(6.0))
                    .max(prepaint.metrics.callout_bar_width + px(4.0));
                let right_inset = (prepaint.metrics.callout_padding_x - px(6.0)).max(px(4.0));
                let card = Bounds::new(
                    point(
                        bounds.origin.x + left_inset,
                        bounds.origin.y + top - px(2.0) + lift_dy,
                    ),
                    size(
                        (bounds.size.width - left_inset - right_inset).max(px(1.0)),
                        (bottom - top).max(px(1.0)) + px(4.0),
                    ),
                );
                return Some(LiftPass {
                    first,
                    last,
                    dy: lift_dy,
                    inner_card: Some((card, t)),
                });
            }
            let card = Bounds::new(
                point(
                    bounds.origin.x - px(6.0),
                    bounds.origin.y + top - px(3.0) + lift_dy,
                ),
                size(
                    bounds.size.width + px(12.0),
                    (bottom - top).max(px(1.0)) + px(6.0),
                ),
            );
            paint_lift_card(window, card, t, &palette);
            Some(LiftPass {
                first,
                last,
                dy: lift_dy,
                inner_card: None,
            })
        });
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            prepaint.paint_document(
                bounds,
                PaintPass {
                    preview: preview.as_ref(),
                    floating: false,
                    spawn: spawn_preview.as_ref(),
                    spawn_pass: false,
                    fold: fold_preview.as_ref(),
                    delete: delete_preview.as_ref(),
                    delete_pass: false,
                    lift: block_lift_pass,
                    callout_expand: callout_expand_draw,
                    drop_settle: drop_settle_preview.as_ref(),
                    drop_settle_pass: false,
                    metrics: None,
                    palette: None,
                    layout: &prepaint.layout,
                },
                hovered_card,
                Some(&anim_rc.borrow()),
                loading_pulse,
                diagram_rendering,
                window,
                cx,
            );
            if let Some(fp) = &fold_preview {
                let body_clip = fp.body_clip(bounds).intersect(&bounds);
                if body_clip.size.width > Pixels::ZERO && body_clip.size.height > Pixels::ZERO {
                    let (body_layout, range) = if fp.folding {
                        (fp.prev_layout.as_ref(), fp.prev_body_range)
                    } else {
                        (prepaint.layout.as_ref(), Some((fp.first + 1, fp.last)))
                    };
                    if let Some((first, last)) = range {
                        window.with_content_mask(
                            Some(ContentMask { bounds: body_clip }),
                            |window| {
                                prepaint.paint_callout_body_lines(
                                    body_layout,
                                    first..=last,
                                    bounds,
                                    fp.body_dy,
                                    Some(&anim_rc.borrow()),
                                    window,
                                    cx,
                                );
                                fp.paint_body_fade(window, body_clip, &prepaint.metrics, &palette);
                            },
                        );
                    }
                }
            }
        });
        if let Some(sp) = &spawn_preview {
            sp.paint_underlay(window, bounds, &palette);
            let outer_mask = window.content_mask().bounds;
            let sub_clip = sp
                .clip_mask(bounds, prepaint.layout.line_height)
                .intersect(&outer_mask);
            if sub_clip.size.width > Pixels::ZERO && sub_clip.size.height > Pixels::ZERO {
                window.with_content_mask(Some(ContentMask { bounds: sub_clip }), |window| {
                    prepaint.paint_document(
                        bounds,
                        PaintPass {
                            preview: None,
                            floating: false,
                            spawn: Some(sp),
                            spawn_pass: true,
                            fold: None,
                            delete: None,
                            delete_pass: false,
                            lift: None,
                            callout_expand: None,
                            drop_settle: None,
                            drop_settle_pass: false,
                            metrics: None,
                            palette: None,
                            layout: &prepaint.layout,
                        },
                        hovered_card,
                        Some(&anim_rc.borrow()),
                        loading_pulse,
                        diagram_rendering,
                        window,
                        cx,
                    );
                    sp.paint_overlay(
                        window,
                        &prepaint.layout,
                        bounds,
                        sub_clip,
                        &prepaint.metrics,
                        &palette,
                    );
                });
            }
        }
        if let Some(dp) = &delete_preview {
            let outer_mask = window.content_mask().bounds;
            let del_clip = dp.clip_mask(bounds).intersect(&outer_mask);
            if del_clip.size.width > Pixels::ZERO && del_clip.size.height > Pixels::ZERO {
                window.with_content_mask(Some(ContentMask { bounds: del_clip }), |window| {
                    prepaint.paint_document(
                        bounds,
                        PaintPass {
                            preview: None,
                            floating: false,
                            spawn: None,
                            spawn_pass: false,
                            fold: None,
                            delete: Some(dp),
                            delete_pass: true,
                            lift: None,
                            callout_expand: None,
                            drop_settle: None,
                            drop_settle_pass: false,
                            metrics: None,
                            palette: None,
                            layout: dp.prev_layout.as_ref(),
                        },
                        None,
                        None,
                        0.0,
                        false,
                        window,
                        cx,
                    );
                    dp.paint_fade(window, del_clip, &palette);
                });
            }
        }
        if let Some((band_top, band_bottom, alpha)) = focus_dim_draw {
            paint_focus_dim(
                window,
                bounds,
                band_top,
                band_bottom,
                alpha,
                focus_dim_cfg,
                &palette,
            );
        }
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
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
            && let Some((flash_line, alpha)) = jump_flash_draw
            && alpha > 0.01
            && let Some(line) = prepaint.layout.lines.get(flash_line)
        {
            let mut flash = fill(
                Bounds::new(
                    point(
                        bounds.origin.x - px(8.0),
                        bounds.origin.y + line.y - px(2.0),
                    ),
                    size(bounds.size.width + px(16.0), line.height + px(4.0)),
                ),
                palette.link.opacity(alpha * 0.14),
            );
            flash.corner_radii = Corners::all(px(6.0));
            window.paint_quad(flash);
        }
        if preview.is_none()
            && let Some((flash_range, alpha)) = edit_flash_draw
            && alpha > 0.01
        {
            if !flash_range.is_empty() {
                for rect in prepaint.layout.selection_rects(
                    flash_range.start,
                    flash_range.end,
                    bounds.size.width,
                ) {
                    let mut flash = fill(
                        Bounds::new(
                            point(
                                bounds.origin.x + rect.origin.x - px(2.0),
                                bounds.origin.y + rect.origin.y,
                            ),
                            size(rect.size.width + px(4.0), rect.size.height),
                        ),
                        palette.link.opacity(alpha * 0.18),
                    );
                    flash.corner_radii = Corners::all(px(3.0));
                    window.paint_quad(flash);
                }
            } else {
                let at = prepaint.layout.position_for_index(flash_range.start);
                let h = prepaint.layout.line_height_at(flash_range.start);
                let mut flash = fill(
                    Bounds::new(
                        point(bounds.origin.x + at.x - px(7.0), bounds.origin.y + at.y),
                        size(px(14.0), h),
                    ),
                    palette.link.opacity(alpha * 0.20),
                );
                flash.corner_radii = Corners::all(px(4.0));
                window.paint_quad(flash);
            }
        }

        if let Some(settle) = &drop_settle_preview {
            if settle.flash_alpha > 0.003 {
                let in_callout = prepaint
                    .layout
                    .callout_boxes
                    .iter()
                    .any(|c| c.first < settle.moved_first && settle.moved_last <= c.last);
                let (glow_x, glow_w) = if in_callout {
                    let inset = (prepaint.metrics.callout_padding_x - px(4.0))
                        .max(prepaint.metrics.callout_bar_width + px(4.0));
                    (
                        bounds.origin.x + inset,
                        (bounds.size.width - inset * 2.0).max(px(1.0)),
                    )
                } else {
                    (bounds.origin.x - px(4.0), bounds.size.width + px(8.0))
                };
                let glow_rect = Bounds::new(
                    point(glow_x, bounds.origin.y + settle.moved_top - px(2.0)),
                    size(
                        glow_w,
                        (settle.moved_bottom - settle.moved_top).max(px(1.0)) + px(4.0),
                    ),
                );
                let mut glow = fill(glow_rect, palette.link.opacity(settle.flash_alpha));
                glow.corner_radii = Corners::all(px(6.0));
                window.paint_quad(glow);
            }
            if settle.gliding() {
                let shifted_bounds = Bounds::new(
                    bounds.origin + point(settle.moved_dx, Pixels::ZERO),
                    bounds.size,
                );
                window.paint_layer(|window| {
                    prepaint.paint_document(
                        shifted_bounds,
                        PaintPass {
                            preview: None,
                            floating: false,
                            spawn: None,
                            spawn_pass: false,
                            fold: None,
                            delete: None,
                            delete_pass: false,
                            lift: None,
                            callout_expand: None,
                            drop_settle: Some(settle),
                            drop_settle_pass: true,
                            metrics: None,
                            palette: None,
                            layout: &prepaint.layout,
                        },
                        None,
                        None,
                        0.0,
                        false,
                        window,
                        cx,
                    );
                });
            }
        }

        if let Some(preview) = &preview {
            let is_block_drag = matches!(preview.source, Handle::Block(_));
            if let Handle::Block(from) = preview.source {
                // Dim the stationary source block in-place without washing out an enclosing
                // callout's left accent bar, border, or tinted background.
                let enclosing = prepaint
                    .layout
                    .block_boxes
                    .get(from)
                    .and_then(|b| prepaint.layout.enclosing_callout(b));
                let (src_rect, veil_color) = if let Some(c) = enclosing {
                    let left_inset = (prepaint.metrics.callout_padding_x - px(4.0))
                        .max(prepaint.metrics.callout_bar_width + px(4.0));
                    let right_inset = (prepaint.metrics.callout_padding_x - px(4.0)).max(px(4.0));
                    let top = preview.geometry.bounds.origin.y.max(c.top + px(2.0));
                    let bottom = (preview.geometry.bounds.origin.y
                        + preview.geometry.bounds.size.height)
                        .min(c.bottom - px(2.0));
                    let (_, c_bg, _) = super::style::callout_colors(c.color, palette.dark);
                    let card_bg = palette.background.blend(c_bg);
                    (
                        Bounds::new(
                            point(bounds.origin.x + left_inset, bounds.origin.y + top),
                            size(
                                (bounds.size.width - left_inset - right_inset).max(px(1.0)),
                                (bottom - top).max(px(1.0)),
                            ),
                        ),
                        card_bg.opacity(0.65),
                    )
                } else {
                    (
                        Bounds::new(
                            bounds.origin + preview.geometry.bounds.origin,
                            preview.geometry.bounds.size,
                        ),
                        palette.background.opacity(0.65),
                    )
                };
                window.with_content_mask(Some(ContentMask { bounds }), |window| {
                    let mut veil = fill(src_rect, veil_color);
                    veil.corner_radii = Corners::all(px(6.0));
                    window.paint_quad(veil);
                });
            }

            if is_block_drag && let Some(snap) = &prepaint.drag_card {
                // Free 2D X/Y 0.80x scaled translucent floating drag card.
                let card_origin = block_drag_card_origin(preview.mouse, preview.grab);
                let clipped = snap.height > MAX_BLOCK_DRAG_CARD_HEIGHT;
                let card_height = snap.height.min(MAX_BLOCK_DRAG_CARD_HEIGHT);
                let inner = Bounds::new(card_origin, size(snap.width, card_height));
                let pad_x = px(10.0);
                let pad_y = px(6.0);
                let card = Bounds::new(
                    point(inner.origin.x - pad_x, inner.origin.y - pad_y),
                    size(
                        inner.size.width + pad_x * 2.0,
                        inner.size.height + pad_y * 2.0,
                    ),
                );
                window.paint_layer(|window| {
                    let radii = Corners::all(px(9.0));
                    window.paint_drop_shadows(
                        card,
                        radii,
                        &[
                            BoxShadow {
                                color: palette.drag_shadow.opacity(0.45),
                                offset: point(Pixels::ZERO, px(2.0)),
                                blur_radius: px(6.0),
                                spread_radius: Pixels::ZERO,
                                inset: false,
                            },
                            BoxShadow {
                                color: palette.drag_shadow.opacity(0.85),
                                offset: point(Pixels::ZERO, px(10.0)),
                                blur_radius: px(22.0),
                                spread_radius: px(-4.0),
                                inset: false,
                            },
                        ],
                    );
                    let bg = palette.drag_background.opacity(BLOCK_DRAG_OPACITY);
                    window.paint_quad(quad(
                        card,
                        radii,
                        bg,
                        Edges::all(px(1.0)),
                        palette.code_block_border.opacity(0.85),
                        BorderStyle::Solid,
                    ));
                    let content_mask = clipped.then_some(ContentMask { bounds: inner });
                    window.with_content_mask(content_mask, |window| {
                        prepaint.paint_document(
                            inner,
                            PaintPass {
                                preview: None,
                                floating: false,
                                spawn: None,
                                spawn_pass: false,
                                fold: None,
                                delete: None,
                                delete_pass: false,
                                lift: None,
                                callout_expand: None,
                                drop_settle: None,
                                drop_settle_pass: false,
                                metrics: Some(snap.metrics),
                                palette: Some(snap.palette),
                                layout: &snap.layout,
                            },
                            None,
                            None,
                            0.0,
                            false,
                            window,
                            cx,
                        );
                    });
                    if clipped {
                        let fade_h = px(28.0);
                        let steps = 7usize;
                        let step_h = fade_h / steps as f32;
                        let fade_top = card.origin.y + card.size.height - fade_h - px(1.0);
                        for i in 0..steps {
                            let t = (i + 1) as f32 / steps as f32;
                            let strip = Bounds::new(
                                point(card.origin.x + px(1.0), fade_top + step_h * i as f32),
                                size(
                                    (card.size.width - px(2.0)).max(Pixels::ZERO),
                                    step_h + px(0.5),
                                ),
                            );
                            let mut q = fill(strip, bg.opacity(t * t * 0.92));
                            if i + 1 == steps {
                                q.corner_radii = Corners {
                                    top_left: Pixels::ZERO,
                                    top_right: Pixels::ZERO,
                                    bottom_right: px(8.0),
                                    bottom_left: px(8.0),
                                };
                            }
                            window.paint_quad(q);
                        }
                    }
                });
            } else {
                // Table row/column floating drag card (keeps its existing 1D table motion).
                let geometry = preview.geometry.bounds;
                let mut inner = Bounds::new(
                    bounds.origin + geometry.origin + preview.offset,
                    geometry.size,
                );
                let handle_width = px(BlockMetrics::HANDLE_WIDTH);
                let mut handle: Option<(Point<Pixels>, u8, u8)> = None;
                match preview.source {
                    Handle::Block(_) => {}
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
                            spawn: None,
                            spawn_pass: false,
                            fold: None,
                            delete: None,
                            delete_pass: false,
                            lift: None,
                            callout_expand: None,
                            drop_settle: None,
                            drop_settle_pass: false,
                            metrics: None,
                            palette: None,
                            layout: &prepaint.layout,
                        },
                        None,
                        None,
                        0.0,
                        false,
                        window,
                        cx,
                    );
                });
            }

            // Paint the crisp horizontal drop indicator bar on top so it is never hidden by the card.
            let expand_dy = callout_expand_draw.map_or(Pixels::ZERO, |(_, _, dy)| dy);
            if let Some(target) = preview.target
                && let Some(ind) = prepaint.layout.drop_indicator(
                    target,
                    bounds.size.width,
                    &prepaint.metrics,
                    expand_dy,
                )
            {
                let accent = ind
                    .highlight_callout
                    .and_then(|start| {
                        prepaint
                            .layout
                            .callout_boxes
                            .iter()
                            .find(|c| c.start == start)
                    })
                    .map_or(palette.link, |c| {
                        super::style::callout_colors(c.color, palette.dark).0
                    });
                let y = bounds.origin.y + ind.y;
                let left = bounds.origin.x + ind.left;
                let right = bounds.origin.x + ind.right;
                let bar = Bounds::new(
                    point(left, y - px(1.0)),
                    size((right - left).max(px(4.0)), px(2.0)),
                );
                window.paint_quad(fill(bar, accent).corner_radii(Corners::all(px(1.0))));
                let dot = Bounds::new(point(left - px(3.0), y - px(3.0)), size(px(6.0), px(6.0)));
                window.paint_quad(quad(
                    dot,
                    Corners::all(px(3.0)),
                    palette.background,
                    Edges::all(px(1.5)),
                    accent,
                    BorderStyle::Solid,
                ));
            }
        }

        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            let layout_ref = &prepaint.layout;
            let spawn_ref = spawn_preview.as_ref();
            let fold_ref = fold_preview.as_ref();
            let delete_ref = delete_preview.as_ref();
            let fold_chevron = fold_ref.map(|fp| (fp.start, fp.chevron_open));
            prepaint.controls.paint(
                palette,
                |y_win| {
                    let y_local = y_win - bounds.origin.y;
                    if let Some(sp) = spawn_ref {
                        sp.control_dy(y_local, layout_ref)
                    } else if let Some(fp) = fold_ref {
                        fp.control_dy(y_local, layout_ref)
                    } else if let Some(dp) = delete_ref {
                        dp.control_dy(y_local, layout_ref)
                    } else if let Some(lift) = block_lift_pass
                        && layout_ref
                            .line_for_y(y_local)
                            .is_some_and(|l| l >= lift.first && l <= lift.last)
                    {
                        Some(lift.dy)
                    } else {
                        Some(Pixels::ZERO)
                    }
                },
                fold_chevron,
                window,
                cx,
            );
        });

        let layout = prepaint.layout.clone();
        let scroll_y = prepaint.scroll_y;
        self.editor.update(cx, |editor, _| {
            editor.layout = Some(layout);
            editor.last_bounds = Some(bounds);
            editor.block_controls.clone_from(&prepaint.controls.buttons);
            editor.hovered_control = prepaint.controls.hovered;
            editor.hovered_control_blocks = prepaint.controls.hovered_blocks;
            editor.block_control_clip = prepaint.controls.clip;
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
        hovered_card: Option<usize>,
        anim: Option<&super::EditorAnim>,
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
            let (accent, bg, border) = super::style::callout_colors(callout.color, palette.dark);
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

    #[allow(clippy::too_many_arguments)]
    fn paint_callout_body_lines(
        &self,
        layout: &EditorLayout,
        lines: std::ops::RangeInclusive<usize>,
        bounds: Bounds<Pixels>,
        dy: Pixels,
        anim: Option<&super::EditorAnim>,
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
                    point(bounds.origin.x + line.x + px(super::image::INSET), img_top),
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

#[cfg(test)]
mod inline_code_tests {
    use super::*;

    #[gpui::test]
    fn inline_code_background_uses_only_rows_containing_code(cx: &mut gpui::TestAppContext) {
        let cx = cx.add_empty_window();
        cx.update(|window, _| {
            let text = SharedString::from("aaaa bbbb cccc dddd");
            let run = TextRun {
                len: text.len(),
                font: window.text_style().font(),
                color: window.text_style().color,
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let lines = window
                .text_system()
                .shape_text(text, px(16.0), &[run], Some(px(55.0)), None)
                .unwrap();
            let line = &lines[0];
            let boundary = line.wrap_boundaries()[0];
            let start = line.runs()[boundary.run_ix].glyphs[boundary.glyph_ix].index;
            let height = px(24.0);
            let starts_at_wrap: Vec<_> =
                inline_code_segments(line, start..start + 1, height).collect();
            assert_eq!(starts_at_wrap.len(), 1);
            assert_eq!(starts_at_wrap[0].0, point(Pixels::ZERO, height));
            let ends_at_wrap: Vec<_> =
                inline_code_segments(line, start - 1..start, height).collect();
            assert_eq!(ends_at_wrap.len(), 1);
            assert_eq!(ends_at_wrap[0].0.y, Pixels::ZERO);
            assert_eq!(
                inline_code_segments(line, start - 1..start + 1, height).count(),
                2
            );
        });
    }
}
