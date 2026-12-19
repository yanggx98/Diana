//! Native GPUI vector renderer for [`CanvasView`].
//!
//! Renders the infinite guide background, all `diana-core::canvas` primitives (in both `Crisp` and
//! `Sketch` modes, with all 9 `FillStyle`s, 4 `CornerRadius` presets, 3 `StrokeWidth`s, dashed
//! strokes, and 4 `ArrowHead`s), active drawing previews, selection overlay with 8 circular
//! handles, marquee selection box, and eraser sweep trail.

use std::{collections::HashMap, sync::Arc};

use diana_core::canvas::{
    ArrowHead, CanvasColor, CanvasDoc, CanvasElement, ConnectorSnap, ElementKind, FillStyle,
    GRID_STEP, HIGHLIGHTER_OPACITY, HIGHLIGHTER_WIDTH_MULTIPLIER, RectF, SHAPE_LABEL_FONT_SIZE,
    SmartGuideLine, StrokeBrush, StrokeFeel, StrokePass, TextAlign as CanvasTextAlign, Vec2,
    arrowhead_geometry, build_brush_geometry, element_bounds, element_fill_polygon,
    element_stroke_passes, element_stroke_paths, element_visual_bounds, generate_fill_geometry,
    geometry::{
        diamond_outline_polyline, ellipse_outline_polyline, sketch_filled_arrowhead_polygon,
        sketch_open_arrowhead_passes, smooth_freehand_curves,
    },
    handle_positions, shape_snap_points,
};
use gpui::{
    App, BorderStyle, Bounds, ContentMask, Corners, Edges, FontWeight, Hsla, LineCap, LineJoin,
    PathBuilder, PathStyle, Pixels, Point, RenderImage, SharedString, StrokeOptions, TextAlign,
    TextRun, Window, fill, hsla, point, px, quad, size,
};

use super::{
    CanvasView, DragState, GridMode, HANDLE_RADIUS_PX, NoteCardPreview, TextEditTarget,
    rgba_to_hsla, selection_accent_color,
};

/// Immutable frame snapshot captured during `Render` and painted inside the GPUI `canvas` callback.
pub(crate) struct CanvasPaintSnapshot {
    doc: CanvasDoc,
    stroke_feel: StrokeFeel,
    stroke_brush: StrokeBrush,
    pan: (f32, f32),
    zoom: f32,
    grid_mode: GridMode,
    dark: bool,
    bg: Hsla,
    fg: Hsla,
    editing_target: Option<TextEditTarget>,
    editing_card_id: Option<u64>,
    preview_element: Option<CanvasElement>,
    selection_frame: Option<RectF>,
    selected_connector: Option<(Vec2, Vec2)>,
    snap_preview: Option<ConnectorSnap>,
    smart_guides: Vec<SmartGuideLine>,
    image_cache: HashMap<u64, Arc<RenderImage>>,
    note_previews: HashMap<String, NoteCardPreview>,
    marquee: Option<RectF>,
    eraser_trail: Vec<Vec2>,
}

impl CanvasPaintSnapshot {
    pub(crate) fn from_view(
        view: &CanvasView,
        stroke_feel: StrokeFeel,
        stroke_brush: StrokeBrush,
        dark: bool,
        bg: Hsla,
        fg: Hsla,
    ) -> Self {
        let editing_target = view.text_edit.as_ref().map(|e| e.target);
        let editing_card_id = view.card_edit.as_ref().map(|c| c.element_id);
        let preview_element = view.active_preview_element();
        let is_creating = matches!(
            view.drag,
            Some(DragState::CreateFreehand { .. } | DragState::CreateShape { .. })
        );
        let selected_connector = if is_creating {
            None
        } else {
            view.selected_single_connector().map(|(_, s, e)| (s, e))
        };
        let selection_frame = if is_creating || selected_connector.is_some() {
            None
        } else {
            view.selection_frame_world()
        };
        let snap_preview = view.snap_preview;
        let smart_guides = view.smart_guides.clone();
        let image_cache = view.image_cache.clone();
        let note_previews = view.note_previews.clone();
        let marquee = match &view.drag {
            Some(DragState::Marquee {
                start_world,
                current_world,
                ..
            }) => Some(RectF::from_points(*start_world, *current_world)),
            _ => None,
        };
        let eraser_trail = match &view.drag {
            Some(DragState::Erase { trail, .. }) => trail.clone(),
            _ => Vec::new(),
        };

        Self {
            doc: view.doc.clone(),
            stroke_feel,
            stroke_brush,
            pan: view.pan,
            zoom: view.zoom,
            grid_mode: view.grid_mode,
            dark,
            bg,
            fg,
            editing_target,
            editing_card_id,
            preview_element,
            selection_frame,
            selected_connector,
            snap_preview,
            smart_guides,
            image_cache,
            note_previews,
            marquee,
            eraser_trail,
        }
    }

    pub(crate) fn paint(&self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        let to_screen = |p: Vec2| -> Point<Pixels> {
            point(
                bounds.origin.x + bounds.size.width * 0.5 + px(self.pan.0 + p.x * self.zoom),
                bounds.origin.y + bounds.size.height * 0.5 + px(self.pan.1 + p.y * self.zoom),
            )
        };

        // Compute world-space viewport AABB for culling (padded generously for strokes/handles).
        let vw = f32::from(bounds.size.width);
        let vh = f32::from(bounds.size.height);
        let pad_world = 48.0 / self.zoom;
        let view_min_x = (-vw * 0.5 - self.pan.0) / self.zoom - pad_world;
        let view_min_y = (-vh * 0.5 - self.pan.1) / self.zoom - pad_world;
        let view_max_x = (vw * 0.5 - self.pan.0) / self.zoom + pad_world;
        let view_max_y = (vh * 0.5 - self.pan.1) / self.zoom + pad_world;
        let viewport_world = RectF::new(
            view_min_x,
            view_min_y,
            (view_max_x - view_min_x).max(1.0),
            (view_max_y - view_min_y).max(1.0),
        );

        // 1. Background guide grid (Dots / Lines / None).
        self.paint_grid(bounds, viewport_world, &to_screen, window);

        // 2. Document elements (AABB culled).
        for el in &self.doc.elements {
            if self.editing_target == Some(TextEditTarget::ExistingText(el.id)) {
                continue;
            }
            if !element_visual_bounds(el, self.stroke_feel).intersects(viewport_world) {
                continue;
            }
            self.paint_element(el, &to_screen, window, cx);
        }

        // 3. In-progress creation preview.
        if let Some(preview) = &self.preview_element {
            self.paint_element(preview, &to_screen, window, cx);
        }

        // 4. Selection overlay (2 endpoint handles for a single connector, else 8-handle box).
        if let Some((start, end)) = self.selected_connector {
            self.paint_connector_handles(start, end, &to_screen, window);
        } else if let Some(frame) = self.selection_frame {
            self.paint_selection_overlay(frame, &to_screen, window);
        }

        // 4b. Active magnetic shape edge/vertex snap feedback for connectors.
        if let Some(snap) = self.snap_preview {
            self.paint_snap_indicator(snap, &to_screen, window);
        }

        // 4c. Smart alignment guides while dragging elements.
        if !self.smart_guides.is_empty() {
            self.paint_smart_guides(&to_screen, window);
        }

        // 5. Marquee selection rectangle.
        if let Some(marquee) = self.marquee {
            self.paint_marquee(marquee, &to_screen, window);
        }

        // 6. Eraser sweep trail feedback.
        if self.eraser_trail.len() >= 2 {
            self.paint_eraser_trail(&to_screen, window);
        }
    }

    fn paint_grid(
        &self,
        bounds: Bounds<Pixels>,
        viewport_world: RectF,
        to_screen: &impl Fn(Vec2) -> Point<Pixels>,
        window: &mut Window,
    ) {
        if self.grid_mode == GridMode::None {
            return;
        }
        // Adapt grid spacing when zoomed far out so dots/lines never crowd into a solid sheet.
        let base_step = GRID_STEP;
        let step = if self.zoom < 0.45 {
            base_step * 4.0
        } else if self.zoom < 0.75 {
            base_step * 2.0
        } else {
            base_step
        };

        let start_x = (viewport_world.left() / step).floor() as i32;
        let end_x = (viewport_world.right() / step).ceil() as i32;
        let start_y = (viewport_world.top() / step).floor() as i32;
        let end_y = (viewport_world.bottom() / step).ceil() as i32;

        match self.grid_mode {
            GridMode::None => {}
            GridMode::Dots => {
                let dot_color = self.fg.opacity(if self.dark { 0.16 } else { 0.15 });
                let r = (1.0_f32 * self.zoom.sqrt()).clamp(0.85, 1.5);
                let d = px(r * 2.0);
                // Cap total dots to stay ultra-fast even on huge monitors.
                let cols = (end_x - start_x).max(0) as usize;
                let rows = (end_y - start_y).max(0) as usize;
                if cols.saturating_mul(rows) > 12_000 {
                    return;
                }
                for gy in start_y..=end_y {
                    let wy = gy as f32 * step;
                    for gx in start_x..=end_x {
                        let p = to_screen(Vec2::new(gx as f32 * step, wy));
                        if p.x < bounds.origin.x - px(4.0)
                            || p.x > bounds.origin.x + bounds.size.width + px(4.0)
                            || p.y < bounds.origin.y - px(4.0)
                            || p.y > bounds.origin.y + bounds.size.height + px(4.0)
                        {
                            continue;
                        }
                        let mut dot = fill(
                            Bounds::new(point(p.x - px(r), p.y - px(r)), size(d, d)),
                            dot_color,
                        );
                        dot.corner_radii = Corners::all(px(r));
                        window.paint_quad(dot);
                    }
                }
            }
            GridMode::Lines => {
                let line_color = self.fg.opacity(if self.dark { 0.08 } else { 0.07 });
                let top = bounds.origin.y;
                let bottom = bounds.origin.y + bounds.size.height;
                let left = bounds.origin.x;
                let right = bounds.origin.x + bounds.size.width;
                let thickness = px(1.0);
                for gx in start_x..=end_x {
                    let sx = to_screen(Vec2::new(gx as f32 * step, 0.0)).x;
                    if sx >= left && sx <= right {
                        window.paint_quad(fill(
                            Bounds::new(point(sx, top), size(thickness, bottom - top)),
                            line_color,
                        ));
                    }
                }
                for gy in start_y..=end_y {
                    let sy = to_screen(Vec2::new(0.0, gy as f32 * step)).y;
                    if sy >= top && sy <= bottom {
                        window.paint_quad(fill(
                            Bounds::new(point(left, sy), size(right - left, thickness)),
                            line_color,
                        ));
                    }
                }
            }
        }
    }

    fn paint_element(
        &self,
        el: &CanvasElement,
        to_screen: &impl Fn(Vec2) -> Point<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let opacity = el.style.clamped_opacity();
        if opacity <= 0.001 {
            return;
        }
        let stroke_color = rgba_to_hsla(el.style.stroke.stroke_rgba(self.dark)).opacity(opacity);
        let sw = (el.style.stroke_width.px() * self.zoom).max(0.6);

        // 1. Fill layer for fillable closed shapes (pure flat, zero drop shadow).
        if el.kind.is_fillable() {
            self.paint_fill(el, opacity, to_screen, window);
        }

        // 2. Primary stroke / primitive layer.
        match &el.kind {
            ElementKind::Freehand { points } => match points.as_slice() {
                [] => {}
                [only] => {
                    let center = to_screen(*only);
                    let r = (sw * 0.5).max(1.0);
                    let mut dot = fill(
                        Bounds::new(
                            point(center.x - px(r), center.y - px(r)),
                            size(px(r * 2.0), px(r * 2.0)),
                        ),
                        stroke_color,
                    );
                    dot.corner_radii = Corners::all(px(r));
                    window.paint_quad(dot);
                }
                pts => {
                    if self.stroke_brush == StrokeBrush::Default
                        && el.style.stroke_style.dash_pattern().is_none()
                    {
                        let curves = smooth_freehand_curves(pts);
                        if !curves.is_empty() {
                            let mut pb = round_stroke_builder(sw);
                            pb.move_to(to_screen(curves[0].0));
                            for (_, ctrl, p1) in curves {
                                pb.curve_to(to_screen(p1), to_screen(ctrl));
                            }
                            if let Ok(path) = pb.build() {
                                window.paint_path(path, stroke_color);
                            }
                        }
                    } else {
                        let passes = element_stroke_passes(el, self.stroke_feel);
                        self.paint_stroke_passes(
                            &passes,
                            el.style.stroke_width.px(),
                            stroke_color,
                            el.id,
                            to_screen,
                            window,
                        );
                    }
                }
            },
            ElementKind::Highlighter { points } => {
                let hsw = sw * HIGHLIGHTER_WIDTH_MULTIPLIER;
                let hcolor = stroke_color.opacity(stroke_color.a * HIGHLIGHTER_OPACITY);
                match points.as_slice() {
                    [] => {}
                    [only] => {
                        let p = to_screen(*only);
                        let half = (hsw * 0.5).max(1.5);
                        window.paint_quad(fill(
                            Bounds::new(
                                point(p.x - px(half), p.y - px(half)),
                                size(px(half * 2.0), px(half * 2.0)),
                            ),
                            hcolor,
                        ));
                    }
                    pts => {
                        let curves = smooth_freehand_curves(pts);
                        if !curves.is_empty() {
                            let mut pb = square_stroke_builder(hsw);
                            pb.move_to(to_screen(curves[0].0));
                            for (_, ctrl, p1) in curves {
                                pb.curve_to(to_screen(p1), to_screen(ctrl));
                            }
                            if let Ok(path) = pb.build() {
                                window.paint_path(path, hcolor);
                            }
                        }
                    }
                }
            }
            ElementKind::Image {
                origin, size: sz, ..
            } => {
                let r = RectF::new(origin.x, origin.y, sz.x, sz.y).normalized();
                let tl = to_screen(Vec2::new(r.left(), r.top()));
                let br = to_screen(Vec2::new(r.right(), r.bottom()));
                let img_bounds = Bounds::new(
                    tl,
                    size((br.x - tl.x).max(px(1.0)), (br.y - tl.y).max(px(1.0))),
                );
                let radii = Corners::all(px(4.0));
                if let Some(data) = self.image_cache.get(&el.id) {
                    window
                        .paint_image(img_bounds, img_bounds, radii, data.clone(), 0, false)
                        .ok();
                }
                window.paint_quad(quad(
                    img_bounds,
                    radii,
                    hsla(0.0, 0.0, 0.0, 0.0),
                    Edges::all(px(1.0)),
                    self.fg.opacity(0.14),
                    BorderStyle::Solid,
                ));
            }
            ElementKind::NoteCard {
                origin,
                size: sz,
                note_path,
                title,
                excerpt,
            } => {
                let (live_title, live_excerpt, missing) =
                    if let Some(p) = self.note_previews.get(note_path) {
                        (p.title.as_str(), p.excerpt.as_str(), p.missing)
                    } else {
                        (title.as_str(), excerpt.as_str(), false)
                    };
                self.paint_card(
                    CardPaint {
                        rect: RectF::new(origin.x, origin.y, sz.x, sz.y).normalized(),
                        title: live_title,
                        body: live_excerpt,
                        is_note_card: true,
                        missing,
                        hide_text: false,
                        accent: &el.style.stroke,
                        opacity,
                    },
                    to_screen,
                    window,
                    cx,
                );
            }
            ElementKind::TextCard {
                origin,
                size: sz,
                title,
                body,
            } => {
                self.paint_card(
                    CardPaint {
                        rect: RectF::new(origin.x, origin.y, sz.x, sz.y).normalized(),
                        title,
                        body,
                        is_note_card: false,
                        missing: false,
                        hide_text: self.editing_card_id == Some(el.id),
                        accent: &el.style.stroke,
                        opacity,
                    },
                    to_screen,
                    window,
                    cx,
                );
            }
            ElementKind::Rect { .. }
            | ElementKind::Ellipse { .. }
            | ElementKind::Diamond { .. } => {
                let passes = element_stroke_passes(el, self.stroke_feel);
                self.paint_stroke_passes(
                    &passes,
                    el.style.stroke_width.px(),
                    stroke_color,
                    el.id,
                    to_screen,
                    window,
                );
                if let Some(label) = el.shape_label()
                    && self.editing_target != Some(TextEditTarget::ShapeLabel(el.id))
                {
                    let r = element_bounds(el).normalized();
                    let center = r.center();
                    let font_size = SHAPE_LABEL_FONT_SIZE;
                    let line_h = font_size * 1.35;
                    let line_count = label.split('\n').count().max(1) as f32;
                    let total_h = line_count * line_h;
                    let label_origin = Vec2::new(center.x, center.y - total_h * 0.5);
                    let mut label_color = if el.style.fill == FillStyle::Solid {
                        rgba_to_hsla(el.style.stroke.solid_contrast_rgba(self.dark))
                    } else {
                        rgba_to_hsla(CanvasColor::Ink.stroke_rgba(self.dark))
                    };
                    label_color.a *= opacity;
                    self.paint_text(
                        TextPaint {
                            origin: label_origin,
                            content: label,
                            font_size,
                            align: CanvasTextAlign::Center,
                            color: label_color,
                        },
                        to_screen,
                        window,
                        cx,
                    );
                }
            }
            ElementKind::Connector {
                start,
                end,
                start_head,
                end_head,
                ..
            } => {
                let passes = element_stroke_passes(el, self.stroke_feel);
                self.paint_stroke_passes(
                    &passes,
                    el.style.stroke_width.px(),
                    stroke_color,
                    el.id,
                    to_screen,
                    window,
                );
                self.paint_arrowhead(
                    ArrowPaint {
                        tip: *start,
                        from: *end,
                        head: *start_head,
                        world_sw: el.style.stroke_width.px(),
                        screen_sw: sw,
                        color: stroke_color,
                        seed: el.id ^ 0x101,
                    },
                    to_screen,
                    window,
                );
                self.paint_arrowhead(
                    ArrowPaint {
                        tip: *end,
                        from: *start,
                        head: *end_head,
                        world_sw: el.style.stroke_width.px(),
                        screen_sw: sw,
                        color: stroke_color,
                        seed: el.id ^ 0x202,
                    },
                    to_screen,
                    window,
                );
            }
            ElementKind::Text {
                origin,
                content,
                font_size,
                align,
            } => {
                self.paint_text(
                    TextPaint {
                        origin: *origin,
                        content,
                        font_size: *font_size,
                        align: *align,
                        color: stroke_color,
                    },
                    to_screen,
                    window,
                    cx,
                );
            }
        }
    }

    fn paint_fill(
        &self,
        el: &CanvasElement,
        opacity: f32,
        to_screen: &impl Fn(Vec2) -> Point<Pixels>,
        window: &mut Window,
    ) {
        match el.style.fill {
            FillStyle::None => {}
            FillStyle::Tint => {
                let color = rgba_to_hsla(el.style.stroke.tint_rgba(self.dark)).opacity(opacity);
                self.paint_solid_shape_fill(el, color, to_screen, window);
            }
            FillStyle::Card => {
                let color = rgba_to_hsla(CanvasColor::card_fill_rgba(self.dark)).opacity(opacity);
                self.paint_solid_shape_fill(el, color, to_screen, window);
            }
            FillStyle::Solid => {
                let color = rgba_to_hsla(el.style.stroke.stroke_rgba(self.dark)).opacity(opacity);
                self.paint_solid_shape_fill(el, color, to_screen, window);
            }
            FillStyle::Hatch
            | FillStyle::CrossHatch
            | FillStyle::Dots
            | FillStyle::Zigzag
            | FillStyle::Marker => {
                let geom = generate_fill_geometry(el, self.stroke_feel);
                if geom.strokes.is_empty() && geom.dots.is_empty() {
                    return;
                }
                let color = rgba_to_hsla(el.style.stroke.stroke_rgba(self.dark))
                    .opacity(geom.alpha * opacity);
                if !geom.strokes.is_empty() {
                    let sw = (geom.stroke_width * self.zoom).max(0.6);
                    paint_polylines(&geom.strokes, sw, color, to_screen, window);
                }
                if !geom.dots.is_empty() {
                    for (center, radius) in geom.dots {
                        let p = to_screen(center);
                        let r = (radius * self.zoom).max(0.75);
                        let mut dot = fill(
                            Bounds::new(
                                point(p.x - px(r), p.y - px(r)),
                                size(px(r * 2.0), px(r * 2.0)),
                            ),
                            color,
                        );
                        dot.corner_radii = Corners::all(px(r));
                        window.paint_quad(dot);
                    }
                }
            }
        }
    }

    fn paint_solid_shape_fill(
        &self,
        el: &CanvasElement,
        color: Hsla,
        to_screen: &impl Fn(Vec2) -> Point<Pixels>,
        window: &mut Window,
    ) {
        if let Some(poly) = element_fill_polygon(el, self.stroke_feel) {
            paint_filled_polygon(&poly, color, to_screen, window);
            return;
        }
        match &el.kind {
            ElementKind::Rect {
                origin,
                size: sz,
                radius,
            } => {
                let r = RectF::new(origin.x, origin.y, sz.x, sz.y).normalized();
                if r.w <= 0.1 || r.h <= 0.1 {
                    return;
                }
                let tl = to_screen(Vec2::new(r.x, r.y));
                let br = to_screen(Vec2::new(r.right(), r.bottom()));
                let rad = radius.px().min(r.w * 0.5).min(r.h * 0.5).max(0.0) * self.zoom;
                let mut q = fill(Bounds::new(tl, size(br.x - tl.x, br.y - tl.y)), color);
                q.corner_radii = Corners::all(px(rad));
                window.paint_quad(q);
            }
            ElementKind::Ellipse { origin, size: sz } => {
                let r = RectF::new(origin.x, origin.y, sz.x, sz.y).normalized();
                if r.w <= 0.1 || r.h <= 0.1 {
                    return;
                }
                let pts = ellipse_outline_polyline(*origin, *sz, 56);
                paint_filled_polygon(&pts, color, to_screen, window);
            }
            ElementKind::Diamond { origin, size: sz } => {
                let r = RectF::new(origin.x, origin.y, sz.x, sz.y).normalized();
                if r.w <= 0.1 || r.h <= 0.1 {
                    return;
                }
                let pts = diamond_outline_polyline(*origin, *sz);
                paint_filled_polygon(&pts, color, to_screen, window);
            }
            _ => {}
        }
    }

    fn paint_arrowhead(
        &self,
        arrow: ArrowPaint,
        to_screen: &impl Fn(Vec2) -> Point<Pixels>,
        window: &mut Window,
    ) {
        let Some(geom) = arrowhead_geometry(arrow.tip, arrow.from, arrow.head, arrow.world_sw)
        else {
            return;
        };
        if geom.filled {
            let pts = if self.stroke_feel == StrokeFeel::Sketch {
                sketch_filled_arrowhead_polygon(
                    arrow.tip,
                    arrow.from,
                    arrow.head,
                    arrow.world_sw,
                    arrow.seed,
                )
                .unwrap_or(geom.points)
            } else {
                geom.points
            };
            paint_filled_polygon(&pts, arrow.color, to_screen, window);
            let mut closed = pts;
            if let Some(&first) = closed.first() {
                closed.push(first);
            }
            let edge_w = (arrow.screen_sw * 0.45).max(0.8);
            paint_polylines(&[closed], edge_w, arrow.color, to_screen, window);
        } else if self.stroke_brush != StrokeBrush::Default {
            let passes = if self.stroke_feel == StrokeFeel::Sketch {
                sketch_open_arrowhead_passes(arrow.tip, arrow.from, arrow.world_sw, arrow.seed)
            } else {
                vec![
                    StrokePass::primary(vec![geom.points[0], geom.points[1]]),
                    StrokePass::primary(vec![geom.points[1], geom.points[2]]),
                ]
            };
            self.paint_stroke_passes(
                &passes,
                arrow.world_sw,
                arrow.color,
                arrow.seed,
                to_screen,
                window,
            );
        } else if self.stroke_feel == StrokeFeel::Sketch {
            let passes =
                sketch_open_arrowhead_passes(arrow.tip, arrow.from, arrow.world_sw, arrow.seed);
            self.paint_stroke_passes(
                &passes,
                arrow.world_sw,
                arrow.color,
                arrow.seed,
                to_screen,
                window,
            );
        } else {
            paint_polylines(
                &[geom.points],
                arrow.screen_sw,
                arrow.color,
                to_screen,
                window,
            );
        }
    }

    fn paint_stroke_passes(
        &self,
        passes: &[StrokePass],
        world_stroke_width: f32,
        base_color: Hsla,
        seed: u64,
        to_screen: &impl Fn(Vec2) -> Point<Pixels>,
        window: &mut Window,
    ) {
        if self.stroke_brush == StrokeBrush::Default {
            let screen_base = (world_stroke_width * self.zoom).max(0.6);
            paint_stroke_passes(passes, screen_base, base_color, to_screen, window);
            return;
        }
        for (idx, pass) in passes.iter().enumerate() {
            if pass.points.len() < 2 {
                continue;
            }
            if matches!(
                self.stroke_brush,
                StrokeBrush::Crayon | StrokeBrush::OilPastel
            ) && !pass.is_primary()
            {
                continue;
            }
            let pass_world_sw = (world_stroke_width * pass.width_scale).max(0.5);
            let geom = build_brush_geometry(
                &pass.points,
                pass_world_sw,
                self.stroke_brush,
                seed.wrapping_add((idx as u64).wrapping_mul(997)),
            );
            for (poly, op) in geom.polygons {
                let c = Hsla {
                    a: (base_color.a * pass.opacity_scale * op).clamp(0.0, 1.0),
                    ..base_color
                };
                paint_filled_polygon(&poly, c, to_screen, window);
            }
            for (line, ws, op) in geom.polylines {
                let sw = (pass_world_sw * ws * self.zoom).max(0.5);
                let c = Hsla {
                    a: (base_color.a * pass.opacity_scale * op).clamp(0.0, 1.0),
                    ..base_color
                };
                paint_polylines(&[line], sw, c, to_screen, window);
            }
            for (center, radius, op) in geom.dots {
                let p = to_screen(center);
                let r = (radius * self.zoom).max(0.55);
                let c = Hsla {
                    a: (base_color.a * pass.opacity_scale * op).clamp(0.0, 1.0),
                    ..base_color
                };
                let mut dot = fill(
                    Bounds::new(
                        point(p.x - px(r), p.y - px(r)),
                        size(px(r * 2.0), px(r * 2.0)),
                    ),
                    c,
                );
                dot.corner_radii = Corners::all(px(r * 0.35));
                window.paint_quad(dot);
            }
        }
    }

    fn paint_text(
        &self,
        text_spec: TextPaint<'_>,
        to_screen: &impl Fn(Vec2) -> Point<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let scaled_fs = (text_spec.font_size * self.zoom).max(4.0);
        let line_height = px(scaled_fs * 1.35);
        let style = window.text_style();
        let base_screen = to_screen(text_spec.origin);

        for (line_idx, line) in text_spec.content.split('\n').enumerate() {
            if line.is_empty() {
                continue;
            }
            let text: SharedString = line.to_owned().into();
            let run = TextRun {
                len: text.len(),
                font: style.font(),
                color: text_spec.color,
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let shaped = window
                .text_system()
                .shape_line(text, px(scaled_fs), &[run], None);
            let x = match text_spec.align {
                CanvasTextAlign::Left => base_screen.x,
                CanvasTextAlign::Center => base_screen.x - shaped.width() * 0.5,
                CanvasTextAlign::Right => base_screen.x - shaped.width(),
            };
            let y = base_screen.y + line_height * (line_idx as f32);
            let _ = shaped.paint(point(x, y), line_height, TextAlign::Left, None, window, cx);
        }
    }

    fn paint_card(
        &self,
        card: CardPaint<'_>,
        to_screen: &impl Fn(Vec2) -> Point<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let r = card.rect;
        let tl = to_screen(Vec2::new(r.left(), r.top()));
        let br = to_screen(Vec2::new(r.right(), r.bottom()));
        let w = (br.x - tl.x).max(px(1.0));
        let h = (br.y - tl.y).max(px(1.0));
        let bounds = Bounds::new(tl, size(w, h));
        let radius = px((10.0 * self.zoom).clamp(4.0, 14.0));
        let radii = Corners::all(radius);

        let mut card_bg = rgba_to_hsla(CanvasColor::card_fill_rgba(self.dark));
        card_bg.a *= card.opacity;
        window.paint_quad(quad(
            bounds,
            radii,
            card_bg,
            Edges::all(px(0.0)),
            hsla(0.0, 0.0, 0.0, 0.0),
            BorderStyle::Solid,
        ));

        if *card.accent != CanvasColor::Ink {
            let mut tint = rgba_to_hsla(card.accent.tint_rgba(self.dark));
            tint.a *= 0.65 * card.opacity;
            window.paint_quad(quad(
                bounds,
                radii,
                tint,
                Edges::all(px(0.0)),
                hsla(0.0, 0.0, 0.0, 0.0),
                BorderStyle::Solid,
            ));
        }

        let border_color = if card.missing {
            rgba_to_hsla(CanvasColor::Rose.stroke_rgba(self.dark)).opacity(0.65 * card.opacity)
        } else if *card.accent == CanvasColor::Ink {
            self.fg
                .opacity(if self.dark { 0.18 } else { 0.16 } * card.opacity)
        } else {
            rgba_to_hsla(card.accent.stroke_rgba(self.dark)).opacity(0.75 * card.opacity)
        };

        let strip_color = if card.missing {
            Some(
                rgba_to_hsla(CanvasColor::Rose.stroke_rgba(self.dark)).opacity(0.78 * card.opacity),
            )
        } else if *card.accent != CanvasColor::Ink {
            Some(rgba_to_hsla(card.accent.stroke_rgba(self.dark)).opacity(0.8 * card.opacity))
        } else if card.is_note_card {
            Some(
                rgba_to_hsla(CanvasColor::Blue.stroke_rgba(self.dark)).opacity(0.72 * card.opacity),
            )
        } else {
            None
        };

        let header_h = px(34.0 * self.zoom);
        let pad_x = px(12.0 * self.zoom);
        let has_header = card.is_note_card || !card.title.trim().is_empty();

        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            if let Some(sc) = strip_color {
                let strip_h = px((3.0 * self.zoom).max(2.0));
                window.paint_quad(fill(
                    Bounds::new(bounds.origin, size(bounds.size.width, strip_h)),
                    sc,
                ));
            }

            if !card.hide_text && self.zoom >= 0.35 {
                let base_style = window.text_style();
                let fg_color =
                    rgba_to_hsla(CanvasColor::Ink.stroke_rgba(self.dark)).opacity(card.opacity);
                let muted_color =
                    rgba_to_hsla(CanvasColor::Gray.stroke_rgba(self.dark)).opacity(card.opacity);

                let mut body_y = bounds.origin.y + px(12.0 * self.zoom);
                if has_header {
                    let title_fs = (13.5 * self.zoom).clamp(7.0, 48.0);
                    let title_lh = px(title_fs * 1.3);
                    let mut title_font = base_style.font();
                    title_font.weight = FontWeight::SEMIBOLD;
                    let title_str = if card.title.trim().is_empty() {
                        "Note"
                    } else {
                        card.title.trim()
                    };
                    let title_text: SharedString = title_str.to_owned().into();
                    let run = TextRun {
                        len: title_text.len(),
                        font: title_font,
                        color: fg_color,
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    };
                    let shaped =
                        window
                            .text_system()
                            .shape_line(title_text, px(title_fs), &[run], None);
                    let title_y =
                        bounds.origin.y + (header_h - title_lh) * 0.5 + px(1.5 * self.zoom);
                    let _ = shaped.paint(
                        point(bounds.origin.x + pad_x, title_y),
                        title_lh,
                        TextAlign::Left,
                        None,
                        window,
                        cx,
                    );

                    // Subtle jump indicator ("↗") in top-right of NoteCard header.
                    if card.is_note_card && !card.missing {
                        let badge: SharedString = "↗".into();
                        let badge_run = TextRun {
                            len: badge.len(),
                            font: base_style.font(),
                            color: muted_color.opacity(0.85),
                            background_color: None,
                            underline: None,
                            strikethrough: None,
                        };
                        let shaped_badge = window.text_system().shape_line(
                            badge,
                            px(title_fs * 0.95),
                            &[badge_run],
                            None,
                        );
                        let bx = bounds.right() - pad_x - shaped_badge.width();
                        let _ = shaped_badge.paint(
                            point(bx, title_y),
                            title_lh,
                            TextAlign::Left,
                            None,
                            window,
                            cx,
                        );
                    }

                    // Header divider line
                    let div_y = bounds.origin.y + header_h;
                    window.paint_quad(fill(
                        Bounds::new(
                            point(bounds.origin.x, div_y),
                            size(bounds.size.width, px(1.0)),
                        ),
                        self.fg.opacity(0.10 * card.opacity),
                    ));
                    body_y = div_y + px(8.0 * self.zoom);
                }

                let body_fs = (12.0 * self.zoom).clamp(6.5, 42.0);
                let body_lh = px(body_fs * 1.45);
                let wrap_w = (bounds.size.width - pad_x * 2.0).max(px(24.0));
                let body_color = if card.missing {
                    rgba_to_hsla(CanvasColor::Rose.stroke_rgba(self.dark))
                        .opacity(0.85 * card.opacity)
                } else if card.is_note_card {
                    muted_color
                } else {
                    fg_color
                };
                let body_src = if card.missing {
                    "Note not found"
                } else {
                    card.body
                };
                if !body_src.trim().is_empty() {
                    let mut cursor_y = body_y;
                    let max_y = bounds.bottom() - px(8.0 * self.zoom);
                    for para in body_src.split('\n') {
                        if cursor_y + body_lh * 0.5 > max_y {
                            break;
                        }
                        if para.is_empty() {
                            cursor_y += body_lh * 0.65;
                            continue;
                        }
                        let line_text: SharedString = para.to_owned().into();
                        let run = TextRun {
                            len: line_text.len(),
                            font: base_style.font(),
                            color: body_color,
                            background_color: None,
                            underline: None,
                            strikethrough: None,
                        };
                        if let Ok(wrapped) = window.text_system().shape_text(
                            line_text,
                            px(body_fs),
                            &[run],
                            Some(wrap_w),
                            None,
                        ) {
                            for wl in wrapped {
                                let _ = wl.paint(
                                    point(bounds.origin.x + pad_x, cursor_y),
                                    body_lh,
                                    TextAlign::Left,
                                    None,
                                    window,
                                    cx,
                                );
                                cursor_y += body_lh * (wl.wrap_boundaries.len() + 1) as f32;
                                if cursor_y + body_lh * 0.5 > max_y {
                                    break;
                                }
                            }
                        }
                    }
                }
            }
        });

        // Crisp 1.3 px rounded card border painted last over the interior mask.
        window.paint_quad(quad(
            bounds,
            radii,
            hsla(0.0, 0.0, 0.0, 0.0),
            Edges::all(px((1.3 * self.zoom).clamp(1.0, 2.2))),
            border_color,
            BorderStyle::Solid,
        ));
    }

    fn paint_selection_overlay(
        &self,
        frame_world: RectF,
        to_screen: &impl Fn(Vec2) -> Point<Pixels>,
        window: &mut Window,
    ) {
        let accent = selection_accent_color(self.dark);
        let tl = to_screen(Vec2::new(frame_world.left(), frame_world.top()));
        let br = to_screen(Vec2::new(frame_world.right(), frame_world.bottom()));
        let rect = Bounds::new(
            tl,
            size((br.x - tl.x).max(px(1.0)), (br.y - tl.y).max(px(1.0))),
        );

        // 1.2 px primary-blue solid rect with 4 px corner radius.
        window.paint_quad(quad(
            rect,
            Corners::all(px(4.0)),
            hsla(0.0, 0.0, 0.0, 0.0),
            Edges::all(px(1.2)),
            accent,
            BorderStyle::Solid,
        ));

        // 8 circular handles: radius 4 px, solid canvas fill, 1.6 px primary-blue stroke.
        let r = HANDLE_RADIUS_PX;
        let d = px(r * 2.0);
        for (_, world_pos) in handle_positions(frame_world) {
            let p = to_screen(world_pos);
            let handle_rect = Bounds::new(point(p.x - px(r), p.y - px(r)), size(d, d));
            window.paint_quad(quad(
                handle_rect,
                Corners::all(px(r)),
                self.bg,
                Edges::all(px(1.6)),
                accent,
                BorderStyle::Solid,
            ));
        }
    }

    fn paint_connector_handles(
        &self,
        start: Vec2,
        end: Vec2,
        to_screen: &impl Fn(Vec2) -> Point<Pixels>,
        window: &mut Window,
    ) {
        let accent = selection_accent_color(self.dark);
        let r = HANDLE_RADIUS_PX + 0.5;
        let d = px(r * 2.0);
        for world_pos in [start, end] {
            let p = to_screen(world_pos);
            let handle_rect = Bounds::new(point(p.x - px(r), p.y - px(r)), size(d, d));
            window.paint_quad(quad(
                handle_rect,
                Corners::all(px(r)),
                self.bg,
                Edges::all(px(1.8)),
                accent,
                BorderStyle::Solid,
            ));
        }
    }

    fn paint_snap_indicator(
        &self,
        snap: ConnectorSnap,
        to_screen: &impl Fn(Vec2) -> Point<Pixels>,
        window: &mut Window,
    ) {
        let accent = selection_accent_color(self.dark);

        // 1. Softly highlight the target shape's contour and its 8 key vertex/midpoint anchors.
        if let Some(target) = self.doc.get(snap.binding.element_id) {
            let outline = element_stroke_paths(target, StrokeFeel::Crisp);
            paint_polylines(&outline, 2.0, accent.opacity(0.45), to_screen, window);
            let dot_r = 2.6_f32;
            let dot_d = px(dot_r * 2.0);
            for anchor_pt in shape_snap_points(target) {
                let sp = to_screen(anchor_pt);
                let mut dot = fill(
                    Bounds::new(
                        point(sp.x - px(dot_r), sp.y - px(dot_r)),
                        size(dot_d, dot_d),
                    ),
                    accent.opacity(0.42),
                );
                dot.corner_radii = Corners::all(px(dot_r));
                window.paint_quad(dot);
            }
        }

        // 2. Crisp magnetic ring + dot at the exact snapped vertex or edge point.
        let p = to_screen(snap.point);
        let halo_r = if snap.is_vertex { 9.5_f32 } else { 7.5_f32 };
        let halo_d = px(halo_r * 2.0);
        let mut halo = fill(
            Bounds::new(
                point(p.x - px(halo_r), p.y - px(halo_r)),
                size(halo_d, halo_d),
            ),
            accent.opacity(0.24),
        );
        halo.corner_radii = Corners::all(px(halo_r));
        window.paint_quad(halo);

        let core_r = if snap.is_vertex { 4.5_f32 } else { 3.8_f32 };
        let core_d = px(core_r * 2.0);
        window.paint_quad(quad(
            Bounds::new(
                point(p.x - px(core_r), p.y - px(core_r)),
                size(core_d, core_d),
            ),
            Corners::all(px(core_r)),
            self.bg,
            Edges::all(px(2.0)),
            accent,
            BorderStyle::Solid,
        ));
    }

    fn paint_smart_guides(&self, to_screen: &impl Fn(Vec2) -> Point<Pixels>, window: &mut Window) {
        let guide_color = rgba_to_hsla(CanvasColor::Rose.stroke_rgba(self.dark)).opacity(0.85);
        for guide in &self.smart_guides {
            let mut pb = round_stroke_builder(1.1);
            pb.move_to(to_screen(guide.start));
            pb.line_to(to_screen(guide.end));
            if let Ok(path) = pb.build() {
                window.paint_path(path, guide_color);
            }
        }
    }

    fn paint_marquee(
        &self,
        marquee: RectF,
        to_screen: &impl Fn(Vec2) -> Point<Pixels>,
        window: &mut Window,
    ) {
        let accent = selection_accent_color(self.dark);
        let tl = to_screen(Vec2::new(marquee.left(), marquee.top()));
        let br = to_screen(Vec2::new(marquee.right(), marquee.bottom()));
        let rect = Bounds::new(
            tl,
            size((br.x - tl.x).max(px(1.0)), (br.y - tl.y).max(px(1.0))),
        );
        window.paint_quad(quad(
            rect,
            Corners::all(px(2.0)),
            accent.opacity(0.10),
            Edges::all(px(1.0)),
            accent.opacity(0.85),
            BorderStyle::Solid,
        ));
    }

    fn paint_eraser_trail(&self, to_screen: &impl Fn(Vec2) -> Point<Pixels>, window: &mut Window) {
        let trail_color = rgba_to_hsla(CanvasColor::Rose.stroke_rgba(self.dark));
        let n = self.eraser_trail.len();
        for (i, seg) in self.eraser_trail.windows(2).enumerate() {
            let t = (i + 1) as f32 / (n as f32);
            let mut pb = round_stroke_builder(3.0 + t * 5.0);
            pb.move_to(to_screen(seg[0]));
            pb.line_to(to_screen(seg[1]));
            if let Ok(path) = pb.build() {
                window.paint_path(path, trail_color.opacity(0.12 + t * 0.28));
            }
        }
    }
}

#[derive(Clone, Copy)]
struct ArrowPaint {
    tip: Vec2,
    from: Vec2,
    head: ArrowHead,
    world_sw: f32,
    screen_sw: f32,
    color: Hsla,
    seed: u64,
}

#[derive(Clone, Copy)]
struct CardPaint<'a> {
    rect: RectF,
    title: &'a str,
    body: &'a str,
    is_note_card: bool,
    missing: bool,
    hide_text: bool,
    accent: &'a CanvasColor,
    opacity: f32,
}

#[derive(Clone, Copy)]
struct TextPaint<'a> {
    origin: Vec2,
    content: &'a str,
    font_size: f32,
    align: CanvasTextAlign,
    color: Hsla,
}

/// Builds a [`PathBuilder`] with round caps and round joins matching SVG `stroke-linecap/linejoin="round"`.
fn round_stroke_builder(width: f32) -> PathBuilder {
    PathBuilder::fill().with_style(PathStyle::Stroke(StrokeOptions {
        line_width: width.max(0.5),
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        miter_limit: 4.0,
    }))
}

/// Builds a [`PathBuilder`] with square caps and bevel joins matching SVG `stroke-linecap="square" stroke-linejoin="bevel"`.
fn square_stroke_builder(width: f32) -> PathBuilder {
    PathBuilder::fill().with_style(PathStyle::Stroke(StrokeOptions {
        line_width: width.max(0.5),
        line_cap: LineCap::Square,
        line_join: LineJoin::Bevel,
        miter_limit: 4.0,
    }))
}

fn paint_stroke_passes(
    passes: &[StrokePass],
    base_stroke_width: f32,
    base_color: Hsla,
    to_screen: &impl Fn(Vec2) -> Point<Pixels>,
    window: &mut Window,
) {
    for pass in passes {
        if pass.points.len() < 2 {
            continue;
        }
        let sw = (base_stroke_width * pass.width_scale).max(0.5);
        let color = Hsla {
            a: (base_color.a * pass.opacity_scale).clamp(0.0, 1.0),
            ..base_color
        };
        let mut pb = round_stroke_builder(sw);
        pb.move_to(to_screen(pass.points[0]));
        for &pt in &pass.points[1..] {
            pb.line_to(to_screen(pt));
        }
        if let Ok(path) = pb.build() {
            window.paint_path(path, color);
        }
    }
}

fn paint_polylines(
    polylines: &[Vec<Vec2>],
    stroke_width: f32,
    color: Hsla,
    to_screen: &impl Fn(Vec2) -> Point<Pixels>,
    window: &mut Window,
) {
    for poly in polylines {
        if poly.len() < 2 {
            continue;
        }
        let mut pb = round_stroke_builder(stroke_width);
        pb.move_to(to_screen(poly[0]));
        for &pt in &poly[1..] {
            pb.line_to(to_screen(pt));
        }
        if let Ok(path) = pb.build() {
            window.paint_path(path, color);
        }
    }
}

fn paint_filled_polygon(
    points: &[Vec2],
    color: Hsla,
    to_screen: &impl Fn(Vec2) -> Point<Pixels>,
    window: &mut Window,
) {
    if points.len() < 3 {
        return;
    }
    let mut pb = PathBuilder::fill();
    pb.move_to(to_screen(points[0]));
    for &pt in &points[1..] {
        pb.line_to(to_screen(pt));
    }
    pb.close();
    if let Ok(path) = pb.build() {
        window.paint_path(path, color);
    }
}
