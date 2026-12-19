//! Pure 2D geometry, hit-testing, transforms, freehand simplification/smoothing, dash splitting,
//! and deterministic crisp/sketch stroke and fill generators shared by GPUI and SVG rendering.

use std::collections::HashMap;
use std::f32::consts::{PI, TAU};
use std::ops::{Add, Mul, Sub};

use serde::{Deserialize, Serialize};

use super::{
    ArrowHead, CARD_MIN_HEIGHT, CARD_MIN_WIDTH, CanvasDoc, CanvasElement, ConnectorBinding,
    CornerRadius, ElementKind, FillStyle, HIGHLIGHTER_WIDTH_MULTIPLIER, ShapeAnchor, StrokeBrush,
    StrokeFeel, TextAlign,
};

/// Default canvas grid spacing in world pixels (matches the visual dot/line grid).
pub const GRID_STEP: f32 = 20.0;

/// Minimum width/height (px) preserved when resizing closed shapes so they never collapse to zero.
const MIN_SHAPE_SIZE: f32 = 1.0;

/// 2D point / vector in canvas coordinates.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Vec2 {
    pub x: f32,
    pub y: f32,
}

impl Vec2 {
    pub const ZERO: Self = Self { x: 0.0, y: 0.0 };

    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }

    pub fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite()
    }

    pub fn length_sq(self) -> f32 {
        self.x * self.x + self.y * self.y
    }

    pub fn length(self) -> f32 {
        self.length_sq().sqrt()
    }

    pub fn distance_sq(self, other: Self) -> f32 {
        (self - other).length_sq()
    }

    pub fn distance(self, other: Self) -> f32 {
        (self - other).length()
    }

    pub fn dot(self, other: Self) -> f32 {
        self.x * other.x + self.y * other.y
    }

    /// 90-degree counter-clockwise perpendicular vector `(-y, x)`.
    pub fn perp(self) -> Self {
        Self::new(-self.y, self.x)
    }

    pub fn normalized(self) -> Self {
        let len = self.length();
        if len > 1e-6 {
            Self::new(self.x / len, self.y / len)
        } else {
            Self::ZERO
        }
    }

    pub fn lerp(self, other: Self, t: f32) -> Self {
        Self::new(
            self.x + (other.x - self.x) * t,
            self.y + (other.y - self.y) * t,
        )
    }
}

impl Add for Vec2 {
    type Output = Self;
    fn add(self, rhs: Self) -> Self {
        Self::new(self.x + rhs.x, self.y + rhs.y)
    }
}

impl Sub for Vec2 {
    type Output = Self;
    fn sub(self, rhs: Self) -> Self {
        Self::new(self.x - rhs.x, self.y - rhs.y)
    }
}

impl Mul<f32> for Vec2 {
    type Output = Self;
    fn mul(self, rhs: f32) -> Self {
        Self::new(self.x * rhs, self.y * rhs)
    }
}

/// Axis-aligned rectangle in canvas coordinates.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RectF {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl RectF {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    /// Creates a normalized rectangle spanning points `a` and `b`.
    pub fn from_points(a: Vec2, b: Vec2) -> Self {
        let min_x = a.x.min(b.x);
        let min_y = a.y.min(b.y);
        let max_x = a.x.max(b.x);
        let max_y = a.y.max(b.y);
        Self {
            x: min_x,
            y: min_y,
            w: max_x - min_x,
            h: max_y - min_y,
        }
    }

    /// Ensures non-negative `w` and `h`.
    pub fn normalized(self) -> Self {
        let (x, w) = if self.w < 0.0 {
            (self.x + self.w, -self.w)
        } else {
            (self.x, self.w)
        };
        let (y, h) = if self.h < 0.0 {
            (self.y + self.h, -self.h)
        } else {
            (self.y, self.h)
        };
        Self { x, y, w, h }
    }

    pub fn min_x(self) -> f32 {
        self.x.min(self.x + self.w)
    }

    pub fn min_y(self) -> f32 {
        self.y.min(self.y + self.h)
    }

    pub fn max_x(self) -> f32 {
        self.x.max(self.x + self.w)
    }

    pub fn max_y(self) -> f32 {
        self.y.max(self.y + self.h)
    }

    pub fn left(self) -> f32 {
        self.min_x()
    }

    pub fn top(self) -> f32 {
        self.min_y()
    }

    pub fn right(self) -> f32 {
        self.max_x()
    }

    pub fn bottom(self) -> f32 {
        self.max_y()
    }

    pub fn center(self) -> Vec2 {
        let r = self.normalized();
        Vec2::new(r.x + r.w * 0.5, r.y + r.h * 0.5)
    }

    /// True if the rectangle has zero or negative area.
    pub fn is_empty(self) -> bool {
        self.w <= 0.0 || self.h <= 0.0
    }

    /// Expands (or shrinks if `amount < 0`) each side by `amount`.
    pub fn expand(self, amount: f32) -> Self {
        let r = self.normalized();
        let new_w = (r.w + 2.0 * amount).max(0.0);
        let new_h = (r.h + 2.0 * amount).max(0.0);
        let cx = r.x + r.w * 0.5;
        let cy = r.y + r.h * 0.5;
        Self {
            x: cx - new_w * 0.5,
            y: cy - new_h * 0.5,
            w: new_w,
            h: new_h,
        }
    }

    pub fn contains_point(self, p: Vec2) -> bool {
        let r = self.normalized();
        p.x >= r.x && p.x <= r.x + r.w && p.y >= r.y && p.y <= r.y + r.h
    }

    /// Inclusive AABB intersection (works for zero-thickness horizontal/vertical lines too).
    pub fn intersects(self, other: Self) -> bool {
        let a = self.normalized();
        let b = other.normalized();
        a.x <= b.x + b.w && a.x + a.w >= b.x && a.y <= b.y + b.h && a.y + a.h >= b.y
    }

    /// Smallest AABB enclosing both `self` and `other`.
    pub fn union(self, other: Self) -> Self {
        let a = self.normalized();
        let b = other.normalized();
        let min_x = a.x.min(b.x);
        let min_y = a.y.min(b.y);
        let max_x = (a.x + a.w).max(b.x + b.w);
        let max_y = (a.y + a.h).max(b.y + b.h);
        Self {
            x: min_x,
            y: min_y,
            w: max_x - min_x,
            h: max_y - min_y,
        }
    }
}

/// Estimates the rendered bounding size `(width, height)` of multi-line text in canvas pixels.
pub fn estimate_text_size(content: &str, font_size: f32) -> Vec2 {
    let fs = if font_size.is_finite() && font_size > 0.0 {
        font_size
    } else {
        super::DEFAULT_FONT_SIZE
    };
    let line_height = fs * 1.35;
    let mut line_count = 0usize;
    let mut max_w = 0.0f32;
    for line in content.split('\n') {
        line_count += 1;
        let mut w = 0.0f32;
        for ch in line.chars() {
            w += estimate_char_width(ch, fs);
        }
        if w > max_w {
            max_w = w;
        }
    }
    if line_count == 0 {
        line_count = 1;
    }
    Vec2::new(max_w.max(fs * 0.6), (line_count as f32) * line_height)
}

fn estimate_char_width(ch: char, font_size: f32) -> f32 {
    if ch == ' ' {
        font_size * 0.32
    } else if ch == '\t' {
        font_size * 1.28
    } else if matches!(
        ch,
        'i' | 'l' | 'I' | '1' | '.' | ',' | ':' | ';' | '!' | '|' | '\'' | '`'
    ) {
        font_size * 0.35
    } else if ch.is_ascii() {
        font_size * 0.58
    } else {
        // CJK, emoji, and other full-width characters
        font_size * 1.0
    }
}

/// Bounding rectangle of a [`ElementKind::Text`] element given its anchor `origin` and `align`.
pub fn text_bounds(origin: Vec2, content: &str, font_size: f32, align: TextAlign) -> RectF {
    let size = estimate_text_size(content, font_size);
    let x = match align {
        TextAlign::Left => origin.x,
        TextAlign::Center => origin.x - size.x * 0.5,
        TextAlign::Right => origin.x - size.x,
    };
    RectF::new(x, origin.y, size.x, size.y)
}

/// Logical geometric bounding box of an element (used for selection frame and resize handles).
pub fn element_bounds(el: &CanvasElement) -> RectF {
    match &el.kind {
        ElementKind::Freehand { points } | ElementKind::Highlighter { points } => {
            let Some((&first, rest)) = points.split_first() else {
                return RectF::new(0.0, 0.0, 0.0, 0.0);
            };
            let mut min_x = first.x;
            let mut min_y = first.y;
            let mut max_x = first.x;
            let mut max_y = first.y;
            for &p in rest {
                min_x = min_x.min(p.x);
                min_y = min_y.min(p.y);
                max_x = max_x.max(p.x);
                max_y = max_y.max(p.y);
            }
            RectF::new(min_x, min_y, max_x - min_x, max_y - min_y)
        }
        ElementKind::Rect { origin, size, .. }
        | ElementKind::Ellipse { origin, size }
        | ElementKind::Diamond { origin, size }
        | ElementKind::Image { origin, size, .. }
        | ElementKind::NoteCard { origin, size, .. }
        | ElementKind::TextCard { origin, size, .. } => {
            RectF::new(origin.x, origin.y, size.x, size.y).normalized()
        }
        ElementKind::Connector { start, end, .. } => RectF::from_points(*start, *end),
        ElementKind::Text {
            origin,
            content,
            font_size,
            align,
        } => text_bounds(*origin, content, *font_size, *align),
    }
}

/// Visual bounding box including stroke thickness, arrowheads, and sketch jitter.
pub fn element_visual_bounds(el: &CanvasElement, feel: StrokeFeel) -> RectF {
    let base = element_bounds(el);
    let sw = el.style.stroke_width.px();
    let sketch_pad = match feel {
        StrokeFeel::Crisp => 0.0,
        StrokeFeel::Sketch => 3.5,
    };
    match &el.kind {
        ElementKind::Text { .. }
        | ElementKind::Image { .. }
        | ElementKind::NoteCard { .. }
        | ElementKind::TextCard { .. } => base.expand(2.0),
        ElementKind::Highlighter { .. } => base.expand(sw * HIGHLIGHTER_WIDTH_MULTIPLIER * 0.5),
        ElementKind::Connector {
            start,
            end,
            start_head,
            end_head,
            ..
        } => {
            let mut bounds = base.expand(sw * 0.5 + sketch_pad);
            for (tip, from, head) in [(*start, *end, *start_head), (*end, *start, *end_head)] {
                if let Some(geom) = arrowhead_geometry(tip, from, head, sw) {
                    for p in geom.points {
                        let pr = RectF::new(p.x, p.y, 0.0, 0.0).expand(sw * 0.5 + sketch_pad);
                        bounds = bounds.union(pr);
                    }
                }
            }
            bounds
        }
        _ => base.expand(sw * 0.5 + sketch_pad),
    }
}

/// Union of visual bounding boxes across all visible elements in `doc`, or `None` if empty.
pub fn doc_bounds(doc: &CanvasDoc) -> Option<RectF> {
    let mut acc: Option<RectF> = None;
    for el in &doc.elements {
        if let ElementKind::Freehand { points } | ElementKind::Highlighter { points } = &el.kind
            && points.is_empty()
        {
            continue;
        }
        let b = element_visual_bounds(el, doc.stroke_feel);
        acc = Some(match acc {
            Some(prev) => prev.union(b),
            None => b,
        });
    }
    acc
}

/// Shortest Euclidean distance from point `p` to line segment `(a, b)`.
pub fn point_to_segment_distance(p: Vec2, a: Vec2, b: Vec2) -> f32 {
    let ab = b - a;
    let len_sq = ab.length_sq();
    if len_sq <= 1e-10 {
        return p.distance(a);
    }
    let t = ((p - a).dot(ab) / len_sq).clamp(0.0, 1.0);
    let proj = a + ab * t;
    p.distance(proj)
}

/// Returns whether `point` hits `el` within `tolerance` canvas pixels.
pub fn hit_test_element(el: &CanvasElement, point: Vec2, tolerance: f32) -> bool {
    let tol = tolerance.max(0.0);
    let pad = tol + el.style.stroke_width.px() * 0.5;

    match &el.kind {
        ElementKind::Freehand { points } => match points.as_slice() {
            [] => false,
            [only] => point.distance(*only) <= pad,
            pts => pts
                .windows(2)
                .any(|w| point_to_segment_distance(point, w[0], w[1]) <= pad),
        },
        ElementKind::Highlighter { points } => {
            let hpad = tol + el.style.stroke_width.px() * HIGHLIGHTER_WIDTH_MULTIPLIER * 0.5;
            match points.as_slice() {
                [] => false,
                [only] => point.distance(*only) <= hpad,
                pts => pts
                    .windows(2)
                    .any(|w| point_to_segment_distance(point, w[0], w[1]) <= hpad),
            }
        }
        ElementKind::Image { origin, size, .. }
        | ElementKind::NoteCard { origin, size, .. }
        | ElementKind::TextCard { origin, size, .. } => {
            RectF::new(origin.x, origin.y, size.x, size.y)
                .normalized()
                .expand(tol)
                .contains_point(point)
        }
        ElementKind::Rect {
            origin,
            size,
            radius,
        } => {
            let r = RectF::new(origin.x, origin.y, size.x, size.y).normalized();
            let rad = radius.px().min(r.w * 0.5).min(r.h * 0.5);
            let outer = r.expand(pad);
            point_in_rounded_rect(outer, rad + pad, point)
        }
        ElementKind::Ellipse { origin, size } => {
            let r = RectF::new(origin.x, origin.y, size.x, size.y).normalized();
            let c = r.center();
            let rx = r.w * 0.5;
            let ry = r.h * 0.5;
            if rx < 1e-3 && ry < 1e-3 {
                return point.distance(c) <= pad;
            }
            let ox = rx + pad;
            let oy = ry + pad;
            let outer_val = ((point.x - c.x) / ox).powi(2) + ((point.y - c.y) / oy).powi(2);
            outer_val <= 1.0
        }
        ElementKind::Diamond { origin, size } => {
            let r = RectF::new(origin.x, origin.y, size.x, size.y).normalized();
            let verts = diamond_vertices(r);
            let on_edge = (0..4)
                .any(|i| point_to_segment_distance(point, verts[i], verts[(i + 1) % 4]) <= pad);
            on_edge || point_in_diamond(r, point)
        }
        ElementKind::Connector {
            start,
            end,
            start_head,
            end_head,
            ..
        } => {
            if point_to_segment_distance(point, *start, *end) <= pad {
                return true;
            }
            let sw = el.style.stroke_width.px();
            for (tip, from, head) in [(*start, *end, *start_head), (*end, *start, *end_head)] {
                if let Some(geom) = arrowhead_geometry(tip, from, head, sw) {
                    if geom
                        .points
                        .windows(2)
                        .any(|w| point_to_segment_distance(point, w[0], w[1]) <= pad)
                    {
                        return true;
                    }
                    if geom.filled
                        && geom.points.len() >= 3
                        && point_in_polygon(&geom.points, point)
                    {
                        return true;
                    }
                }
            }
            false
        }
        ElementKind::Text {
            origin,
            content,
            font_size,
            align,
        } => text_bounds(*origin, content, *font_size, *align)
            .expand(tol)
            .contains_point(point),
    }
}

/// Topmost (highest z-order) element ID hit by `point` within `tolerance`, or `None`.
pub fn hit_test(doc: &CanvasDoc, point: Vec2, tolerance: f32) -> Option<u64> {
    doc.elements
        .iter()
        .rev()
        .find(|el| hit_test_element(el, point, tolerance))
        .map(|el| el.id)
}

/// Returns element IDs (in document z-order) intersecting marquee `rect`.
pub fn elements_in_rect(doc: &CanvasDoc, rect: RectF) -> Vec<u64> {
    let query = rect.normalized();
    doc.elements
        .iter()
        .filter(|el| {
            let bounds = element_bounds(el);
            if !bounds.intersects(query) {
                return false;
            }
            match &el.kind {
                ElementKind::Connector { start, end, .. } => {
                    segment_intersects_rect(*start, *end, query)
                }
                ElementKind::Freehand { points } | ElementKind::Highlighter { points } => {
                    match points.as_slice() {
                        [] => false,
                        [only] => query.contains_point(*only),
                        pts => pts
                            .windows(2)
                            .any(|w| segment_intersects_rect(w[0], w[1], query)),
                    }
                }
                _ => true,
            }
        })
        .map(|el| el.id)
        .collect()
}

fn segment_intersects_rect(a: Vec2, b: Vec2, r: RectF) -> bool {
    clip_segment_to_aabb(r, a, b).is_some()
}

fn point_in_rounded_rect(r: RectF, rad: f32, p: Vec2) -> bool {
    let r = r.normalized();
    if !r.contains_point(p) {
        return false;
    }
    let rad = rad.min(r.w * 0.5).min(r.h * 0.5).max(0.0);
    if rad <= 1e-4 {
        return true;
    }
    let left_c = r.x + rad;
    let right_c = r.x + r.w - rad;
    let top_c = r.y + rad;
    let bottom_c = r.y + r.h - rad;
    let dx = if p.x < left_c {
        left_c - p.x
    } else if p.x > right_c {
        p.x - right_c
    } else {
        0.0
    };
    let dy = if p.y < top_c {
        top_c - p.y
    } else if p.y > bottom_c {
        p.y - bottom_c
    } else {
        0.0
    };
    dx * dx + dy * dy <= rad * rad + 1e-4
}

fn diamond_vertices(r: RectF) -> [Vec2; 4] {
    let r = r.normalized();
    let cx = r.x + r.w * 0.5;
    let cy = r.y + r.h * 0.5;
    [
        Vec2::new(cx, r.y),
        Vec2::new(r.x + r.w, cy),
        Vec2::new(cx, r.y + r.h),
        Vec2::new(r.x, cy),
    ]
}

fn point_in_diamond(r: RectF, p: Vec2) -> bool {
    let r = r.normalized();
    let rx = r.w * 0.5;
    let ry = r.h * 0.5;
    if rx < 1e-4 || ry < 1e-4 {
        return r.contains_point(p);
    }
    let c = r.center();
    (p.x - c.x).abs() / rx + (p.y - c.y).abs() / ry <= 1.0 + 1e-4
}

fn point_in_polygon(poly: &[Vec2], p: Vec2) -> bool {
    let mut inside = false;
    let n = poly.len();
    if n < 3 {
        return false;
    }
    let mut j = n - 1;
    for i in 0..n {
        let a = poly[i];
        let b = poly[j];
        let crosses = (a.y > p.y) != (b.y > p.y)
            && p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y + 1e-12) + a.x;
        if crosses {
            inside = !inside;
        }
        j = i;
    }
    inside
}

/// The 8 resize handles around a selection bounding box.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ResizeHandle {
    Nw,
    N,
    Ne,
    E,
    Se,
    S,
    Sw,
    W,
}

impl ResizeHandle {
    pub const ALL: [ResizeHandle; 8] = [
        Self::Nw,
        Self::N,
        Self::Ne,
        Self::E,
        Self::Se,
        Self::S,
        Self::Sw,
        Self::W,
    ];
}

/// Position of `handle` on `bounds`.
pub fn handle_position(bounds: RectF, handle: ResizeHandle) -> Vec2 {
    let r = bounds.normalized();
    let cx = r.x + r.w * 0.5;
    let cy = r.y + r.h * 0.5;
    match handle {
        ResizeHandle::Nw => Vec2::new(r.x, r.y),
        ResizeHandle::N => Vec2::new(cx, r.y),
        ResizeHandle::Ne => Vec2::new(r.x + r.w, r.y),
        ResizeHandle::E => Vec2::new(r.x + r.w, cy),
        ResizeHandle::Se => Vec2::new(r.x + r.w, r.y + r.h),
        ResizeHandle::S => Vec2::new(cx, r.y + r.h),
        ResizeHandle::Sw => Vec2::new(r.x, r.y + r.h),
        ResizeHandle::W => Vec2::new(r.x, cy),
    }
}

/// All 8 `(ResizeHandle, Vec2)` pairs on `bounds`.
pub fn handle_positions(bounds: RectF) -> [(ResizeHandle, Vec2); 8] {
    [
        (ResizeHandle::Nw, handle_position(bounds, ResizeHandle::Nw)),
        (ResizeHandle::N, handle_position(bounds, ResizeHandle::N)),
        (ResizeHandle::Ne, handle_position(bounds, ResizeHandle::Ne)),
        (ResizeHandle::E, handle_position(bounds, ResizeHandle::E)),
        (ResizeHandle::Se, handle_position(bounds, ResizeHandle::Se)),
        (ResizeHandle::S, handle_position(bounds, ResizeHandle::S)),
        (ResizeHandle::Sw, handle_position(bounds, ResizeHandle::Sw)),
        (ResizeHandle::W, handle_position(bounds, ResizeHandle::W)),
    ]
}

/// Returns which resize handle (if any) on `bounds` is within `radius` of `point`.
pub fn hit_test_handle(bounds: RectF, point: Vec2, radius: f32) -> Option<ResizeHandle> {
    let r_sq = radius.max(0.0).powi(2);
    let mut best: Option<(ResizeHandle, f32)> = None;
    for (handle, pos) in handle_positions(bounds) {
        let d_sq = point.distance_sq(pos);
        if d_sq <= r_sq && best.is_none_or(|(_, best_d)| d_sq < best_d) {
            best = Some((handle, d_sq));
        }
    }
    best.map(|(h, _)| h)
}

/// Computes signed edges `(x0, y0, x1, y1)` after moving `handle` of `initial` to `target`.
/// If flipped, `x1 < x0` or `y1 < y0` preserves mirror direction for point remapping.
fn resized_signed_edges(
    initial: RectF,
    handle: ResizeHandle,
    target: Vec2,
    keep_aspect: bool,
) -> (f32, f32, f32, f32) {
    let r = initial.normalized();
    let mut x0 = r.x;
    let mut y0 = r.y;
    let mut x1 = r.x + r.w;
    let mut y1 = r.y + r.h;

    if !target.is_finite() {
        return (x0, y0, x1, y1);
    }

    match handle {
        ResizeHandle::Nw => {
            x0 = target.x;
            y0 = target.y;
        }
        ResizeHandle::N => {
            y0 = target.y;
        }
        ResizeHandle::Ne => {
            x1 = target.x;
            y0 = target.y;
        }
        ResizeHandle::E => {
            x1 = target.x;
        }
        ResizeHandle::Se => {
            x1 = target.x;
            y1 = target.y;
        }
        ResizeHandle::S => {
            y1 = target.y;
        }
        ResizeHandle::Sw => {
            x0 = target.x;
            y1 = target.y;
        }
        ResizeHandle::W => {
            x0 = target.x;
        }
    }

    if keep_aspect
        && matches!(
            handle,
            ResizeHandle::Nw | ResizeHandle::Ne | ResizeHandle::Se | ResizeHandle::Sw
        )
        && r.w > 1e-4
        && r.h > 1e-4
    {
        let aspect = r.w / r.h;
        let dx = x1 - x0;
        let dy = y1 - y0;
        let abs_w = dx.abs();
        let abs_h = dy.abs();
        let (target_w, target_h) = if abs_w / aspect >= abs_h {
            (abs_w, abs_w / aspect)
        } else {
            (abs_h * aspect, abs_h)
        };
        let sx = if dx < 0.0 { -1.0 } else { 1.0 };
        let sy = if dy < 0.0 { -1.0 } else { 1.0 };
        match handle {
            ResizeHandle::Se => {
                x1 = x0 + sx * target_w;
                y1 = y0 + sy * target_h;
            }
            ResizeHandle::Nw => {
                x0 = x1 - sx * target_w;
                y0 = y1 - sy * target_h;
            }
            ResizeHandle::Ne => {
                x1 = x0 + sx * target_w;
                y0 = y1 - sy * target_h;
            }
            ResizeHandle::Sw => {
                x0 = x1 - sx * target_w;
                y1 = y0 + sy * target_h;
            }
            _ => {}
        }
    }

    (x0, y0, x1, y1)
}

/// Computes a normalized resized rectangle when dragging `handle` of `initial` to `target`.
/// Cleanly handles negative/flipped drags without producing NaN or negative dimensions.
pub fn resize_rect(initial: RectF, handle: ResizeHandle, target: Vec2, keep_aspect: bool) -> RectF {
    let (x0, y0, x1, y1) = resized_signed_edges(initial, handle, target, keep_aspect);
    let min_x = x0.min(x1);
    let max_x = x0.max(x1);
    let min_y = y0.min(y1);
    let max_y = y0.max(y1);
    let w = (max_x - min_x).max(MIN_SHAPE_SIZE);
    let h = (max_y - min_y).max(MIN_SHAPE_SIZE);
    RectF::new(min_x, min_y, w, h)
}

/// Resizes `el` in place by moving `handle` by `delta`.
/// Supports flipping cleanly across opposite edges without NaN or zero-size corruption.
pub fn resize_element(el: &mut CanvasElement, handle: ResizeHandle, delta: Vec2) {
    if !delta.is_finite() {
        return;
    }
    let old_bounds = element_bounds(el);
    let target = handle_position(old_bounds, handle) + delta;
    *el = resize_element_from(el, handle, target, false);
}

/// Returns a resized copy of `original` when dragging `handle` to `target`.
/// Ideal for interactive dragging from a captured snapshot without cumulative drift.
pub fn resize_element_from(
    original: &CanvasElement,
    handle: ResizeHandle,
    target: Vec2,
    keep_aspect: bool,
) -> CanvasElement {
    let mut out = original.clone();
    if !target.is_finite() {
        return out;
    }
    let old = element_bounds(original);
    let (x0, y0, x1, y1) = resized_signed_edges(old, handle, target, keep_aspect);

    match &mut out.kind {
        ElementKind::Rect { origin, size, .. }
        | ElementKind::Ellipse { origin, size }
        | ElementKind::Diamond { origin, size }
        | ElementKind::Image { origin, size, .. } => {
            let min_x = x0.min(x1);
            let min_y = y0.min(y1);
            let w = (x1 - x0).abs().max(MIN_SHAPE_SIZE);
            let h = (y1 - y0).abs().max(MIN_SHAPE_SIZE);
            *origin = Vec2::new(min_x, min_y);
            *size = Vec2::new(w, h);
        }
        ElementKind::NoteCard { origin, size, .. } | ElementKind::TextCard { origin, size, .. } => {
            let min_x = x0.min(x1);
            let min_y = y0.min(y1);
            let w = (x1 - x0).abs().max(CARD_MIN_WIDTH);
            let h = (y1 - y0).abs().max(CARD_MIN_HEIGHT);
            *origin = Vec2::new(min_x, min_y);
            *size = Vec2::new(w, h);
        }
        ElementKind::Connector {
            start,
            end,
            start_binding,
            end_binding,
            ..
        } => {
            *start = remap_point(*start, old, x0, y0, x1, y1);
            *end = remap_point(*end, old, x0, y0, x1, y1);
            *start_binding = None;
            *end_binding = None;
        }
        ElementKind::Freehand { points } | ElementKind::Highlighter { points } => {
            for p in points.iter_mut() {
                *p = remap_point(*p, old, x0, y0, x1, y1);
            }
        }
        ElementKind::Text {
            origin,
            content,
            font_size,
            align,
        } => {
            let new_h = (y1 - y0).abs().max(8.0);
            let scale = if old.h > 1e-3 { new_h / old.h } else { 1.0 };
            let next_fs = (*font_size * scale).clamp(8.0, 144.0);
            let next_size = estimate_text_size(content, next_fs);
            let min_x = x0.min(x1);
            let min_y = y0.min(y1);
            let new_w = (x1 - x0).abs().max(next_size.x);
            let new_origin_x = match *align {
                TextAlign::Left => min_x,
                TextAlign::Center => min_x + new_w * 0.5,
                TextAlign::Right => min_x + new_w,
            };
            *font_size = next_fs;
            *origin = Vec2::new(new_origin_x, min_y);
        }
    }

    out
}

fn remap_point(p: Vec2, old: RectF, x0: f32, y0: f32, x1: f32, y1: f32) -> Vec2 {
    let nx = if old.w > 1e-4 {
        let t = (p.x - old.x) / old.w;
        x0 + t * (x1 - x0)
    } else {
        (x0 + x1) * 0.5
    };
    let ny = if old.h > 1e-4 {
        let t = (p.y - old.y) / old.h;
        y0 + t * (y1 - y0)
    } else {
        (y0 + y1) * 0.5
    };
    Vec2::new(nx, ny)
}

/// Translates an element by `(dx, dy)`.
pub fn translate_element(el: &mut CanvasElement, dx: f32, dy: f32) {
    if !dx.is_finite() || !dy.is_finite() {
        return;
    }
    let delta = Vec2::new(dx, dy);
    match &mut el.kind {
        ElementKind::Freehand { points } | ElementKind::Highlighter { points } => {
            for p in points {
                *p = *p + delta;
            }
        }
        ElementKind::Rect { origin, .. }
        | ElementKind::Ellipse { origin, .. }
        | ElementKind::Diamond { origin, .. }
        | ElementKind::Text { origin, .. }
        | ElementKind::Image { origin, .. }
        | ElementKind::NoteCard { origin, .. }
        | ElementKind::TextCard { origin, .. } => {
            *origin = *origin + delta;
        }
        ElementKind::Connector { start, end, .. } => {
            *start = *start + delta;
            *end = *end + delta;
        }
    }
}

/// Moves element `id` to the top of the z-order (drawn last). Returns `true` if moved.
pub fn bring_to_front(doc: &mut CanvasDoc, id: u64) -> bool {
    let Some(idx) = doc.index_of(id) else {
        return false;
    };
    if idx + 1 >= doc.elements.len() {
        return false;
    }
    let el = doc.elements.remove(idx);
    doc.elements.push(el);
    true
}

/// Moves element `id` to the bottom of the z-order (drawn first). Returns `true` if moved.
pub fn send_to_back(doc: &mut CanvasDoc, id: u64) -> bool {
    let Some(idx) = doc.index_of(id) else {
        return false;
    };
    if idx == 0 {
        return false;
    }
    let el = doc.elements.remove(idx);
    doc.elements.insert(0, el);
    true
}

/// Moves element `id` one step toward the front of the z-order. Returns `true` if moved.
pub fn move_forward(doc: &mut CanvasDoc, id: u64) -> bool {
    let Some(idx) = doc.index_of(id) else {
        return false;
    };
    if idx + 1 >= doc.elements.len() {
        return false;
    }
    doc.elements.swap(idx, idx + 1);
    true
}

/// Moves element `id` one step toward the back of the z-order. Returns `true` if moved.
pub fn move_backward(doc: &mut CanvasDoc, id: u64) -> bool {
    let Some(idx) = doc.index_of(id) else {
        return false;
    };
    if idx == 0 {
        return false;
    }
    doc.elements.swap(idx - 1, idx);
    true
}

/// Simplifies a freehand polyline using the Douglas-Peucker algorithm.
pub fn simplify_freehand(points: &[Vec2], epsilon: f32) -> Vec<Vec2> {
    if points.len() <= 2 || !epsilon.is_finite() || epsilon <= 0.0 {
        return points.to_vec();
    }
    let mut keep = vec![false; points.len()];
    keep[0] = true;
    keep[points.len() - 1] = true;

    let mut stack = vec![(0usize, points.len() - 1)];
    while let Some((start, end)) = stack.pop() {
        if end <= start + 1 {
            continue;
        }
        let a = points[start];
        let b = points[end];
        let mut max_dist = -1.0f32;
        let mut max_idx = start;
        for (i, &p) in points.iter().enumerate().take(end).skip(start + 1) {
            let d = point_to_segment_distance(p, a, b);
            if d > max_dist {
                max_dist = d;
                max_idx = i;
            }
        }
        if max_dist > epsilon {
            keep[max_idx] = true;
            stack.push((start, max_idx));
            stack.push((max_idx, end));
        }
    }

    points
        .iter()
        .enumerate()
        .filter_map(|(i, &p)| keep[i].then_some(p))
        .collect()
}

/// Converts a freehand polyline into `C1`-smooth midpoint quadratic Bezier segments `(p0, ctrl, p1)`.
pub fn smooth_freehand_curves(points: &[Vec2]) -> Vec<(Vec2, Vec2, Vec2)> {
    match points.len() {
        0 | 1 => Vec::new(),
        2 => {
            let a = points[0];
            let b = points[1];
            vec![(a, a.lerp(b, 0.5), b)]
        }
        3 => vec![(points[0], points[1], points[2])],
        n => {
            let mut out = Vec::with_capacity(n - 2);
            let mut prev = points[0];
            for i in 1..(n - 2) {
                let mid = points[i].lerp(points[i + 1], 0.5);
                out.push((prev, points[i], mid));
                prev = mid;
            }
            out.push((prev, points[n - 2], points[n - 1]));
            out
        }
    }
}

/// Samples a quadratic Bezier curve `(p0, ctrl, p1)` into `steps + 1` points.
pub fn sample_quad_bezier(p0: Vec2, ctrl: Vec2, p1: Vec2, steps: usize) -> Vec<Vec2> {
    let steps = steps.max(1);
    let mut out = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let mt = 1.0 - t;
        let x = mt * mt * p0.x + 2.0 * mt * t * ctrl.x + t * t * p1.x;
        let y = mt * mt * p0.y + 2.0 * mt * t * ctrl.y + t * t * p1.y;
        out.push(Vec2::new(x, y));
    }
    out
}

/// Samples a cubic Bezier curve `(p0, c1, c2, p3)` into `steps + 1` points.
pub fn sample_cubic_bezier(p0: Vec2, c1: Vec2, c2: Vec2, p3: Vec2, steps: usize) -> Vec<Vec2> {
    let steps = steps.max(1);
    let mut out = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let mt = 1.0 - t;
        let mt2 = mt * mt;
        let t2 = t * t;
        let b0 = mt2 * mt;
        let b1 = 3.0 * mt2 * t;
        let b2 = 3.0 * mt * t2;
        let b3 = t2 * t;
        let x = b0 * p0.x + b1 * c1.x + b2 * c2.x + b3 * p3.x;
        let y = b0 * p0.y + b1 * c1.y + b2 * c2.y + b3 * p3.y;
        out.push(Vec2::new(x, y));
    }
    out
}

/// Evaluates [`smooth_freehand_curves`] into a dense polyline (useful for dashed freehand strokes).
pub fn freehand_polyline(points: &[Vec2], steps_per_seg: usize) -> Vec<Vec2> {
    let curves = smooth_freehand_curves(points);
    if curves.is_empty() {
        return points.to_vec();
    }
    let steps = steps_per_seg.max(2);
    let mut out = Vec::with_capacity(curves.len() * steps + 1);
    for (idx, (p0, ctrl, p1)) in curves.into_iter().enumerate() {
        let sampled = sample_quad_bezier(p0, ctrl, p1, steps);
        if idx == 0 {
            out.extend(sampled);
        } else {
            out.extend(sampled.into_iter().skip(1));
        }
    }
    out
}

/// Splits a polyline into dashed sub-polylines with alternating `dash` and `gap` lengths.
///
/// Shared between GPUI rendering and SVG rendering so dashed paths look identical everywhere.
pub fn split_dashed_polyline(points: &[Vec2], dash: f32, gap: f32) -> Vec<Vec<Vec2>> {
    if points.len() < 2 {
        return Vec::new();
    }
    if !dash.is_finite() || !gap.is_finite() || dash <= 1e-4 || gap <= 1e-4 {
        return vec![points.to_vec()];
    }

    let mut result: Vec<Vec<Vec2>> = Vec::new();
    let mut current: Vec<Vec2> = vec![points[0]];
    let mut drawing = true;
    let mut remaining = dash;

    for pair in points.windows(2) {
        let mut start = pair[0];
        let end = pair[1];
        let mut seg_len = start.distance(end);
        if seg_len <= 1e-6 {
            continue;
        }
        let dir = (end - start) * (1.0 / seg_len);

        while seg_len > 1e-6 {
            if seg_len < remaining - 1e-6 {
                if drawing {
                    current.push(end);
                }
                remaining -= seg_len;
                break;
            }
            let next = start + dir * remaining;
            if drawing {
                current.push(next);
                if current.len() >= 2 {
                    result.push(std::mem::take(&mut current));
                } else {
                    current.clear();
                }
                drawing = false;
                let consumed = remaining;
                remaining = gap;
                start = next;
                seg_len -= consumed;
            } else {
                let consumed = remaining;
                drawing = true;
                remaining = dash;
                start = next;
                seg_len -= consumed;
                current.clear();
                current.push(start);
            }
        }
    }

    if drawing && current.len() >= 2 {
        result.push(current);
    }

    result
}

// ---------------------------------------------------------------------------
// Deterministic PRNG & Crisp / Sketch Geometry Generators
// ---------------------------------------------------------------------------

/// Small deterministic SplitMix64 PRNG seeded by `element.id`.
#[derive(Clone, Copy, Debug)]
struct SeededRng(u64);

impl SeededRng {
    fn new(seed: u64) -> Self {
        Self(seed.wrapping_add(0x9e37_79b9_7f4a_7c15))
    }

    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// Uniform `f32` in `[0.0, 1.0)`.
    fn next_f32(&mut self) -> f32 {
        let bits = (self.next_u64() >> 40) as u32;
        bits as f32 / ((1u32 << 24) as f32)
    }

    /// Uniform `f32` in `[-1.0, 1.0)`.
    fn signed(&mut self) -> f32 {
        self.next_f32() * 2.0 - 1.0
    }

    fn range(&mut self, min: f32, max: f32) -> f32 {
        min + (max - min) * self.next_f32()
    }
}

/// Closed polyline approximating a rounded rectangle (crisp).
pub fn rect_outline_polyline(origin: Vec2, size: Vec2, radius: CornerRadius) -> Vec<Vec2> {
    let r = RectF::new(origin.x, origin.y, size.x, size.y).normalized();
    let rad = radius.px().min(r.w * 0.5).min(r.h * 0.5).max(0.0);
    if rad <= 1e-4 {
        return vec![
            Vec2::new(r.x, r.y),
            Vec2::new(r.x + r.w, r.y),
            Vec2::new(r.x + r.w, r.y + r.h),
            Vec2::new(r.x, r.y + r.h),
            Vec2::new(r.x, r.y),
        ];
    }
    let arc_steps = 6usize;
    let corners = [
        (Vec2::new(r.x + r.w - rad, r.y + rad), -PI * 0.5, 0.0),
        (Vec2::new(r.x + r.w - rad, r.y + r.h - rad), 0.0, PI * 0.5),
        (Vec2::new(r.x + rad, r.y + r.h - rad), PI * 0.5, PI),
        (Vec2::new(r.x + rad, r.y + rad), PI, PI * 1.5),
    ];
    let mut pts = Vec::with_capacity(4 * (arc_steps + 1) + 1);
    for (center, start_a, end_a) in corners {
        for i in 0..=arc_steps {
            let t = i as f32 / arc_steps as f32;
            let a = start_a + (end_a - start_a) * t;
            pts.push(Vec2::new(
                center.x + rad * a.cos(),
                center.y + rad * a.sin(),
            ));
        }
    }
    if let Some(&first) = pts.first() {
        pts.push(first);
    }
    pts
}

/// Closed polyline approximating an ellipse (crisp).
pub fn ellipse_outline_polyline(origin: Vec2, size: Vec2, segments: usize) -> Vec<Vec2> {
    let r = RectF::new(origin.x, origin.y, size.x, size.y).normalized();
    let c = r.center();
    let rx = r.w * 0.5;
    let ry = r.h * 0.5;
    let segs = segments.max(12);
    let mut pts = Vec::with_capacity(segs + 1);
    for i in 0..=segs {
        let a = TAU * (i as f32 / segs as f32);
        pts.push(Vec2::new(c.x + rx * a.cos(), c.y + ry * a.sin()));
    }
    pts
}

/// Closed 5-point polyline of a diamond (crisp).
pub fn diamond_outline_polyline(origin: Vec2, size: Vec2) -> Vec<Vec2> {
    let r = RectF::new(origin.x, origin.y, size.x, size.y).normalized();
    let v = diamond_vertices(r);
    vec![v[0], v[1], v[2], v[3], v[0]]
}

/// One styled polyline pass emitted by a stroke generator.
///
/// In [`StrokeFeel::Sketch`] mode, primary and secondary passes carry distinct width and opacity
/// multipliers so double-pass hand-drawn strokes read as organic ink rather than heavy ghosting.
#[derive(Clone, Debug, PartialEq)]
pub struct StrokePass {
    pub points: Vec<Vec2>,
    /// Multiplier applied to the element's base stroke width (`1.0` for primary pass).
    pub width_scale: f32,
    /// Multiplier applied to the element's base stroke opacity (`1.0` for primary pass).
    pub opacity_scale: f32,
}

impl StrokePass {
    #[inline]
    pub fn primary(points: Vec<Vec2>) -> Self {
        Self {
            points,
            width_scale: 1.0,
            opacity_scale: 1.0,
        }
    }

    #[inline]
    pub fn secondary(points: Vec<Vec2>) -> Self {
        Self {
            points,
            width_scale: 0.78,
            opacity_scale: 0.72,
        }
    }

    #[inline]
    pub fn is_primary(&self) -> bool {
        self.width_scale >= 0.99
    }
}

fn sketch_adaptive_offset(dist: f32, roughness: f32) -> f32 {
    let base = if dist < 64.0 {
        (dist / 64.0).powf(0.85) * 1.1
    } else {
        (1.1 + (dist - 64.0).sqrt() * 0.08).min(2.25)
    };
    base * roughness.max(0.1)
}

fn sketch_cubic_segment(
    a: Vec2,
    b: Vec2,
    max_offset: f32,
    scale: f32,
    overshoot_start: bool,
    overshoot_end: bool,
    rng: &mut SeededRng,
) -> Vec<Vec2> {
    let dist = a.distance(b);
    if dist <= 1e-4 {
        return Vec::new();
    }
    let dir = (b - a) * (1.0 / dist);
    let normal = dir.perp();

    let ov_max = (max_offset * 0.85 * scale).min(dist * 0.055);
    let start_along = if overshoot_start {
        -rng.range(0.2, 1.0) * ov_max
    } else {
        rng.signed() * (max_offset * 0.18 * scale)
    };
    let end_along = if overshoot_end {
        rng.range(0.2, 1.0) * ov_max
    } else {
        rng.signed() * (max_offset * 0.18 * scale)
    };
    let start_perp = rng.signed() * (max_offset * 0.28 * scale);
    let end_perp = rng.signed() * (max_offset * 0.28 * scale);

    let p0 = a + dir * start_along + normal * start_perp;
    let p3 = b + dir * end_along + normal * end_perp;

    let t1 = rng.range(0.38, 0.52);
    let t2 = rng.range(0.68, 0.84);
    let bow1 = rng.signed() * max_offset * 0.95 * scale;
    let bow2 = bow1 * rng.range(-0.45, 0.72) + rng.signed() * max_offset * 0.35 * scale;
    let c1 = p0.lerp(p3, t1) + normal * bow1;
    let c2 = p0.lerp(p3, t2) + normal * bow2;
    let steps = ((dist / 16.0).ceil() as usize).clamp(5, 24);
    sample_cubic_bezier(p0, c1, c2, p3, steps)
}

/// Deterministic primary/secondary sketchy line passes between `a` and `b`.
pub fn sketch_line_passes(
    a: Vec2,
    b: Vec2,
    seed: u64,
    roughness: f32,
    overshoot_start: bool,
    overshoot_end: bool,
) -> Vec<StrokePass> {
    let dist = a.distance(b);
    if dist <= 1e-4 {
        return Vec::new();
    }
    let max_offset = sketch_adaptive_offset(dist, roughness);
    let mut rng = SeededRng::new(seed ^ 0x517c_c1b7_2722_0a95);

    let p0 = sketch_cubic_segment(
        a,
        b,
        max_offset,
        1.0,
        overshoot_start,
        overshoot_end,
        &mut rng,
    );
    let p1 = sketch_cubic_segment(
        a,
        b,
        max_offset,
        0.76,
        overshoot_start,
        overshoot_end,
        &mut rng,
    );
    vec![StrokePass::primary(p0), StrokePass::secondary(p1)]
}

/// Deterministic double-pass sketchy line between `a` and `b`.
pub fn sketch_line(a: Vec2, b: Vec2, seed: u64, roughness: f32) -> Vec<Vec<Vec2>> {
    sketch_line_passes(a, b, seed, roughness, false, false)
        .into_iter()
        .map(|p| p.points)
        .collect()
}

fn sketch_rounded_rect_loop(
    r: RectF,
    rad: f32,
    scale: f32,
    include_overshoot: bool,
    rng: &mut SeededRng,
) -> Vec<Vec2> {
    // 4 straight edges + 4 corner quarter-arcs, keeping straight edges taut and corners organic.
    let seg_endpoints = [
        (Vec2::new(r.x + rad, r.y), Vec2::new(r.x + r.w - rad, r.y)),
        (
            Vec2::new(r.x + r.w, r.y + rad),
            Vec2::new(r.x + r.w, r.y + r.h - rad),
        ),
        (
            Vec2::new(r.x + r.w - rad, r.y + r.h),
            Vec2::new(r.x + rad, r.y + r.h),
        ),
        (Vec2::new(r.x, r.y + r.h - rad), Vec2::new(r.x, r.y + rad)),
    ];
    let corners = [
        (Vec2::new(r.x + r.w - rad, r.y + rad), -PI * 0.5, 0.0),
        (Vec2::new(r.x + r.w - rad, r.y + r.h - rad), 0.0, PI * 0.5),
        (Vec2::new(r.x + rad, r.y + r.h - rad), PI * 0.5, PI),
        (Vec2::new(r.x + rad, r.y + rad), PI, PI * 1.5),
    ];

    let min_dim = r.w.min(r.h);
    let corner_jitter = (min_dim * 0.014).clamp(0.22, 1.15) * scale;
    let arc_steps = 6usize;

    // Slight shared anchor jitter at each straight-to-arc junction so edges and arcs meet cleanly.
    let mut junction_offsets = [Vec2::ZERO; 8];
    for off in &mut junction_offsets {
        *off = Vec2::new(rng.signed(), rng.signed()) * (corner_jitter * 0.55);
    }

    let mut pts = Vec::with_capacity(64);
    for side in 0..4 {
        let (a_base, b_base) = seg_endpoints[side];
        let a = a_base + junction_offsets[side * 2];
        let b = b_base + junction_offsets[side * 2 + 1];
        let seg_len = a.distance(b);
        if seg_len > 1e-3 {
            let dir = (b - a) * (1.0 / seg_len);
            let normal = dir.perp();
            let max_off = sketch_adaptive_offset(seg_len, 0.82) * scale;
            let t1 = rng.range(0.36, 0.52);
            let t2 = rng.range(0.68, 0.84);
            let bow1 = rng.signed() * max_off * 0.82;
            let bow2 = bow1 * rng.range(-0.35, 0.65) + rng.signed() * max_off * 0.28;
            let c1 = a.lerp(b, t1) + normal * bow1;
            let c2 = a.lerp(b, t2) + normal * bow2;
            let steps = ((seg_len / 20.0).ceil() as usize).clamp(3, 14);
            let sampled = sample_cubic_bezier(a, c1, c2, b, steps);
            if pts.is_empty() {
                pts.extend(sampled);
            } else {
                pts.extend(sampled.into_iter().skip(1));
            }
        } else if pts.is_empty() {
            pts.push(a);
        }

        // Corner arc from junction `side * 2 + 1` to `((side + 1) % 4) * 2`.
        let (center, start_a, end_a) = corners[side];
        let off_start = junction_offsets[side * 2 + 1];
        let off_end = junction_offsets[((side + 1) % 4) * 2];
        let arc_bulge = rng.signed() * corner_jitter * 0.45;
        for i in 1..=arc_steps {
            let t = i as f32 / arc_steps as f32;
            let angle = start_a + (end_a - start_a) * t;
            let radial = Vec2::new(angle.cos(), angle.sin());
            let base = center + radial * rad;
            let endpoint_blend = off_start.lerp(off_end, t);
            let mid_wobble = radial * (arc_bulge * (t * PI).sin());
            pts.push(base + endpoint_blend + mid_wobble);
        }
    }

    if include_overshoot && pts.len() >= 4 {
        // Gentle hand-drawn closure overshoot along the start of the top edge.
        let p0 = pts[0];
        let p1 = pts[1];
        let dir = (p1 - p0).normalized();
        if dir.length_sq() > 1e-6 {
            let extra = (min_dim * 0.045 * scale).clamp(1.5, 5.5);
            let normal = dir.perp();
            pts.push(p0 + dir * extra + normal * (rng.signed() * corner_jitter * 0.35));
        }
    }

    pts
}

/// Deterministic primary/secondary sketchy rounded rectangle passes.
pub fn sketch_rect_passes(
    origin: Vec2,
    size: Vec2,
    radius: CornerRadius,
    seed: u64,
) -> Vec<StrokePass> {
    let r = RectF::new(origin.x, origin.y, size.x, size.y).normalized();
    let rad = radius.px().min(r.w * 0.5).min(r.h * 0.5).max(0.0);
    if rad <= 1e-4 {
        let corners = [
            Vec2::new(r.x, r.y),
            Vec2::new(r.x + r.w, r.y),
            Vec2::new(r.x + r.w, r.y + r.h),
            Vec2::new(r.x, r.y + r.h),
        ];
        let mut strokes = Vec::with_capacity(8);
        for i in 0..4 {
            let edge_seed = seed.wrapping_mul(31).wrapping_add(i as u64 + 1);
            strokes.extend(sketch_line_passes(
                corners[i],
                corners[(i + 1) % 4],
                edge_seed,
                1.0,
                true,
                true,
            ));
        }
        return strokes;
    }

    let mut rng = SeededRng::new(seed ^ 0x1a2b_3c4d_5e6f_7788);
    let pass0 = sketch_rounded_rect_loop(r, rad, 1.0, true, &mut rng);
    let pass1 = sketch_rounded_rect_loop(r, rad, 0.76, true, &mut rng);
    vec![StrokePass::primary(pass0), StrokePass::secondary(pass1)]
}

/// Deterministic double-pass sketchy rounded rectangle.
pub fn sketch_rect(origin: Vec2, size: Vec2, radius: CornerRadius, seed: u64) -> Vec<Vec<Vec2>> {
    sketch_rect_passes(origin, size, radius, seed)
        .into_iter()
        .map(|p| p.points)
        .collect()
}

fn sketch_ellipse_loop(
    r: RectF,
    jitter: f32,
    steps: usize,
    scale: f32,
    overshoot: f32,
    rng: &mut SeededRng,
) -> Vec<Vec2> {
    let c = r.center();
    let rx = r.w * 0.5;
    let ry = r.h * 0.5;
    let phase_a = rng.range(0.0, TAU);
    let phase_b = rng.range(0.0, TAU);
    let start_angle = rng.range(0.0, TAU);
    let rx_scale = 1.0 + rng.signed() * 0.012 * scale;
    let ry_scale = 1.0 + rng.signed() * 0.012 * scale;
    let cx_off = rng.signed() * jitter * 0.35 * scale;
    let cy_off = rng.signed() * jitter * 0.35 * scale;
    let amp1 = jitter * rng.range(0.4, 0.85) * scale;
    let amp2 = jitter * rng.range(0.2, 0.45) * scale;

    let mut pts = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let a = start_angle + t * (TAU + overshoot);
        let wobble = amp1 * (2.0 * a + phase_a).sin() + amp2 * (3.0 * a + phase_b).cos();
        let x = c.x + cx_off + (rx * rx_scale + wobble) * a.cos();
        let y = c.y + cy_off + (ry * ry_scale + wobble) * a.sin();
        pts.push(Vec2::new(x, y));
    }
    pts
}

/// Deterministic primary/secondary sketchy ellipse passes (with gentle hand-drawn overshoot).
pub fn sketch_ellipse_passes(origin: Vec2, size: Vec2, seed: u64) -> Vec<StrokePass> {
    let r = RectF::new(origin.x, origin.y, size.x, size.y).normalized();
    let rx = r.w * 0.5;
    let ry = r.h * 0.5;
    if rx <= 1e-3 || ry <= 1e-3 {
        return Vec::new();
    }
    let mut rng = SeededRng::new(seed ^ 0x2b3c_4d5e_6f70_8192);
    let min_dim = rx.min(ry);
    let jitter = (min_dim * 0.022).clamp(0.35, 1.75);
    let steps = ((rx.max(ry) * 0.9).ceil() as usize).clamp(28, 64);

    let pass0 = sketch_ellipse_loop(r, jitter, steps, 1.0, 0.16, &mut rng);
    let pass1 = sketch_ellipse_loop(r, jitter, steps, 0.78, 0.09, &mut rng);
    vec![StrokePass::primary(pass0), StrokePass::secondary(pass1)]
}

/// Deterministic double-pass sketchy ellipse (with gentle overshoot like hand-drawn circles).
pub fn sketch_ellipse(origin: Vec2, size: Vec2, seed: u64) -> Vec<Vec<Vec2>> {
    sketch_ellipse_passes(origin, size, seed)
        .into_iter()
        .map(|p| p.points)
        .collect()
}

/// Deterministic primary/secondary sketchy diamond passes.
pub fn sketch_diamond_passes(origin: Vec2, size: Vec2, seed: u64) -> Vec<StrokePass> {
    let r = RectF::new(origin.x, origin.y, size.x, size.y).normalized();
    let v = diamond_vertices(r);
    let mut strokes = Vec::with_capacity(8);
    for i in 0..4 {
        let edge_seed = seed.wrapping_mul(37).wrapping_add(i as u64 + 11);
        strokes.extend(sketch_line_passes(
            v[i],
            v[(i + 1) % 4],
            edge_seed,
            1.0,
            true,
            true,
        ));
    }
    strokes
}

/// Deterministic double-pass sketchy diamond.
pub fn sketch_diamond(origin: Vec2, size: Vec2, seed: u64) -> Vec<Vec<Vec2>> {
    sketch_diamond_passes(origin, size, seed)
        .into_iter()
        .map(|p| p.points)
        .collect()
}

/// Pure geometric representation of one connector arrowhead.
#[derive(Clone, Debug, PartialEq)]
pub struct ArrowHeadGeometry {
    pub kind: ArrowHead,
    /// Open 3-point polyline (`[left, tip, right]`) for [`ArrowHead::OpenV`], or closed polygon
    /// vertices (`[tip, left, right]` for [`ArrowHead::SolidTriangle`],
    /// `[tip, left, notch, right]` for [`ArrowHead::Stealth`]).
    pub points: Vec<Vec2>,
    /// True when the arrowhead should be filled (`SolidTriangle` / `Stealth`).
    pub filled: bool,
}

/// Arrowhead length in pixels scaled proportionally to stroke width.
fn arrowhead_length(stroke_width: f32) -> f32 {
    (10.0 + stroke_width * 2.5).clamp(11.0, 22.0)
}

/// Computes the exact geometry of an arrowhead at `tip` pointing away from `from`.
pub fn arrowhead_geometry(
    tip: Vec2,
    from: Vec2,
    head: ArrowHead,
    stroke_width: f32,
) -> Option<ArrowHeadGeometry> {
    if head == ArrowHead::None {
        return None;
    }
    let dir = (tip - from).normalized();
    if dir.length_sq() <= 1e-6 {
        return None;
    }
    let normal = dir.perp();
    let len = arrowhead_length(stroke_width);

    match head {
        ArrowHead::None => None,
        ArrowHead::OpenV => {
            let half_w = len * 0.48;
            let base = tip - dir * len;
            let left = base + normal * half_w;
            let right = base - normal * half_w;
            Some(ArrowHeadGeometry {
                kind: head,
                points: vec![left, tip, right],
                filled: false,
            })
        }
        ArrowHead::SolidTriangle => {
            let half_w = len * 0.44;
            let base = tip - dir * len;
            let left = base + normal * half_w;
            let right = base - normal * half_w;
            Some(ArrowHeadGeometry {
                kind: head,
                points: vec![tip, left, right],
                filled: true,
            })
        }
        ArrowHead::Stealth => {
            let half_w = len * 0.44;
            let back = tip - dir * (len * 1.12);
            let notch = tip - dir * (len * 0.72);
            let left = back + normal * half_w;
            let right = back - normal * half_w;
            Some(ArrowHeadGeometry {
                kind: head,
                points: vec![tip, left, notch, right],
                filled: true,
            })
        }
    }
}

/// Returns `(trimmed_start, trimmed_end)` for a connector shaft so round line caps do not poke
/// past pointed filled arrowheads (`SolidTriangle` / `Stealth`).
pub fn connector_trimmed_endpoints(
    start: Vec2,
    end: Vec2,
    start_head: ArrowHead,
    end_head: ArrowHead,
    stroke_width: f32,
) -> (Vec2, Vec2) {
    let total = start.distance(end);
    if total <= 1e-4 {
        return (start, end);
    }
    let dir = (end - start) * (1.0 / total);
    let len = arrowhead_length(stroke_width);
    let trim_for = |h: ArrowHead| match h {
        ArrowHead::SolidTriangle => len * 0.75,
        ArrowHead::Stealth => len * 0.65,
        ArrowHead::None | ArrowHead::OpenV => 0.0,
    };
    let s_trim = trim_for(start_head).min(total * 0.45);
    let e_trim = trim_for(end_head).min(total * 0.45);
    (start + dir * s_trim, end - dir * e_trim)
}

/// Deterministic primary/secondary sketchy strokes for an [`ArrowHead::OpenV`] arrowhead.
pub fn sketch_open_arrowhead_passes(
    tip: Vec2,
    from: Vec2,
    stroke_width: f32,
    seed: u64,
) -> Vec<StrokePass> {
    let Some(geom) = arrowhead_geometry(tip, from, ArrowHead::OpenV, stroke_width) else {
        return Vec::new();
    };
    let mut strokes = Vec::with_capacity(4);
    strokes.extend(sketch_line_passes(
        geom.points[0],
        geom.points[1],
        seed ^ 0xaa01,
        0.72,
        false,
        false,
    ));
    strokes.extend(sketch_line_passes(
        geom.points[1],
        geom.points[2],
        seed ^ 0xbb02,
        0.72,
        false,
        false,
    ));
    strokes
}

/// Deterministic sketchy strokes for an [`ArrowHead::OpenV`] arrowhead (2 wing strokes).
pub fn sketch_open_arrowhead(
    tip: Vec2,
    from: Vec2,
    stroke_width: f32,
    seed: u64,
) -> Vec<Vec<Vec2>> {
    sketch_open_arrowhead_passes(tip, from, stroke_width, seed)
        .into_iter()
        .map(|p| p.points)
        .collect()
}

/// Deterministic slightly organic polygon for filled arrowheads (`SolidTriangle` / `Stealth`)
/// in [`StrokeFeel::Sketch`] mode.
pub fn sketch_filled_arrowhead_polygon(
    tip: Vec2,
    from: Vec2,
    head: ArrowHead,
    stroke_width: f32,
    seed: u64,
) -> Option<Vec<Vec2>> {
    let geom = arrowhead_geometry(tip, from, head, stroke_width)?;
    if !geom.filled || geom.points.len() < 3 {
        return None;
    }
    let mut rng = SeededRng::new(seed ^ 0xcc03_dd04);
    let jitter = (arrowhead_length(stroke_width) * 0.055).clamp(0.45, 1.1);
    let verts: Vec<Vec2> = geom
        .points
        .iter()
        .enumerate()
        .map(|(i, &p)| {
            // Keep the tip anchored; gently perturb the wings/notch.
            if i == 0 {
                p
            } else {
                p + Vec2::new(rng.signed(), rng.signed()) * jitter
            }
        })
        .collect();

    let mut out = Vec::with_capacity(verts.len() * 3);
    for i in 0..verts.len() {
        let a = verts[i];
        let b = verts[(i + 1) % verts.len()];
        let dir = (b - a).normalized();
        let normal = dir.perp();
        let mid = a.lerp(b, 0.5) + normal * (rng.signed() * jitter * 0.65);
        let sampled = sample_quad_bezier(a, mid, b, 3);
        if i == 0 {
            out.extend(sampled);
        } else {
            out.extend(sampled.into_iter().skip(1));
        }
    }
    Some(out)
}

/// Returns an organic closed fill polygon matching the primary sketchy contour of `el` when
/// `feel == StrokeFeel::Sketch`, or `None` for crisp mode / non-fillable elements.
pub fn element_fill_polygon(el: &CanvasElement, feel: StrokeFeel) -> Option<Vec<Vec2>> {
    if feel != StrokeFeel::Sketch || !el.kind.is_fillable() {
        return None;
    }
    match &el.kind {
        ElementKind::Rect {
            origin,
            size,
            radius,
        } => {
            let r = RectF::new(origin.x, origin.y, size.x, size.y).normalized();
            if r.w <= 0.5 || r.h <= 0.5 {
                return None;
            }
            let rad = radius.px().min(r.w * 0.5).min(r.h * 0.5).max(0.0);
            if rad <= 1e-4 {
                let corners = [
                    Vec2::new(r.x, r.y),
                    Vec2::new(r.x + r.w, r.y),
                    Vec2::new(r.x + r.w, r.y + r.h),
                    Vec2::new(r.x, r.y + r.h),
                ];
                let mut pts = Vec::with_capacity(48);
                for i in 0..4 {
                    let edge_seed = el.id.wrapping_mul(31).wrapping_add(i as u64 + 1);
                    let mut rng = SeededRng::new(edge_seed ^ 0x517c_c1b7_2722_0a95);
                    let a = corners[i];
                    let b = corners[(i + 1) % 4];
                    let max_offset = sketch_adaptive_offset(a.distance(b), 1.0);
                    let seg = sketch_cubic_segment(a, b, max_offset, 0.9, false, false, &mut rng);
                    if pts.is_empty() {
                        pts.extend(seg);
                    } else {
                        pts.extend(seg.into_iter().skip(1));
                    }
                }
                (pts.len() >= 3).then_some(pts)
            } else {
                let mut rng = SeededRng::new(el.id ^ 0x1a2b_3c4d_5e6f_7788);
                let pts = sketch_rounded_rect_loop(r, rad, 1.0, false, &mut rng);
                (pts.len() >= 3).then_some(pts)
            }
        }
        ElementKind::Ellipse { origin, size } => {
            let r = RectF::new(origin.x, origin.y, size.x, size.y).normalized();
            let rx = r.w * 0.5;
            let ry = r.h * 0.5;
            if rx <= 0.5 || ry <= 0.5 {
                return None;
            }
            let mut rng = SeededRng::new(el.id ^ 0x2b3c_4d5e_6f70_8192);
            let min_dim = rx.min(ry);
            let jitter = (min_dim * 0.022).clamp(0.35, 1.75);
            let steps = ((rx.max(ry) * 0.9).ceil() as usize).clamp(28, 64);
            let pts = sketch_ellipse_loop(r, jitter, steps, 1.0, 0.0, &mut rng);
            (pts.len() >= 3).then_some(pts)
        }
        ElementKind::Diamond { origin, size } => {
            let r = RectF::new(origin.x, origin.y, size.x, size.y).normalized();
            if r.w <= 0.5 || r.h <= 0.5 {
                return None;
            }
            let v = diamond_vertices(r);
            let mut pts = Vec::with_capacity(48);
            for i in 0..4 {
                let edge_seed = el.id.wrapping_mul(37).wrapping_add(i as u64 + 11);
                let mut rng = SeededRng::new(edge_seed ^ 0x517c_c1b7_2722_0a95);
                let a = v[i];
                let b = v[(i + 1) % 4];
                let max_offset = sketch_adaptive_offset(a.distance(b), 1.0);
                let seg = sketch_cubic_segment(a, b, max_offset, 0.9, false, false, &mut rng);
                if pts.is_empty() {
                    pts.extend(seg);
                } else {
                    pts.extend(seg.into_iter().skip(1));
                }
            }
            (pts.len() >= 3).then_some(pts)
        }
        _ => None,
    }
}

/// Returns styled stroke passes for `el` under `feel` (including dash splitting when `Dashed`).
///
/// In [`StrokeFeel::Sketch`] mode, dashed strokes use only the primary pass so overlapping passes
/// never produce cluttered out-of-phase dashes.
pub fn element_stroke_passes(el: &CanvasElement, feel: StrokeFeel) -> Vec<StrokePass> {
    let raw: Vec<StrokePass> = match &el.kind {
        ElementKind::Freehand { points } | ElementKind::Highlighter { points } => {
            if points.len() < 2 {
                Vec::new()
            } else {
                vec![StrokePass::primary(freehand_polyline(points, 8))]
            }
        }
        ElementKind::Rect {
            origin,
            size,
            radius,
        } => match feel {
            StrokeFeel::Crisp => vec![StrokePass::primary(rect_outline_polyline(
                *origin, *size, *radius,
            ))],
            StrokeFeel::Sketch => sketch_rect_passes(*origin, *size, *radius, el.id),
        },
        ElementKind::Ellipse { origin, size } => match feel {
            StrokeFeel::Crisp => vec![StrokePass::primary(ellipse_outline_polyline(
                *origin, *size, 48,
            ))],
            StrokeFeel::Sketch => sketch_ellipse_passes(*origin, *size, el.id),
        },
        ElementKind::Diamond { origin, size } => match feel {
            StrokeFeel::Crisp => vec![StrokePass::primary(diamond_outline_polyline(
                *origin, *size,
            ))],
            StrokeFeel::Sketch => sketch_diamond_passes(*origin, *size, el.id),
        },
        ElementKind::Connector {
            start,
            end,
            start_head,
            end_head,
            ..
        } => {
            let sw = el.style.stroke_width.px();
            let (s, e) = connector_trimmed_endpoints(*start, *end, *start_head, *end_head, sw);
            match feel {
                StrokeFeel::Crisp => vec![StrokePass::primary(vec![s, e])],
                StrokeFeel::Sketch => sketch_line_passes(s, e, el.id, 1.0, false, false),
            }
        }
        ElementKind::NoteCard { origin, size, .. } | ElementKind::TextCard { origin, size, .. } => {
            vec![StrokePass::primary(rect_outline_polyline(
                *origin,
                *size,
                CornerRadius::Medium,
            ))]
        }
        ElementKind::Text { .. } | ElementKind::Image { .. } => Vec::new(),
    };

    if let Some((dash, gap)) = el.style.stroke_style.dash_pattern() {
        raw.into_iter()
            .filter(|pass| feel == StrokeFeel::Crisp || pass.is_primary())
            .flat_map(|pass| {
                let width_scale = pass.width_scale;
                let opacity_scale = pass.opacity_scale;
                split_dashed_polyline(&pass.points, dash, gap)
                    .into_iter()
                    .map(move |pts| StrokePass {
                        points: pts,
                        width_scale,
                        opacity_scale,
                    })
            })
            .collect()
    } else {
        raw
    }
}

/// Returns the stroke polylines for `el` under `feel` (including dash splitting when `Dashed`).
/// Useful for GPUI stroke rendering and geometry inspection.
pub fn element_stroke_paths(el: &CanvasElement, feel: StrokeFeel) -> Vec<Vec<Vec2>> {
    element_stroke_passes(el, feel)
        .into_iter()
        .map(|p| p.points)
        .collect()
}

/// Pure vector geometry produced by applying a [`StrokeBrush`] to a polyline pass.
///
/// Shared by both GPUI canvas rendering and standalone SVG export so brush tips look identical
/// everywhere without raster textures or SVG filters.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BrushGeometry {
    /// Closed filled polygons `(points, opacity_scale)`.
    pub polygons: Vec<(Vec<Vec2>, f32)>,
    /// Open stroked polylines `(points, width_scale, opacity_scale)`.
    pub polylines: Vec<(Vec<Vec2>, f32, f32)>,
    /// Small filled pigment flecks/crumbs `(center, radius, opacity_scale)`.
    pub dots: Vec<(Vec2, f32, f32)>,
}

fn resample_polyline_uniform(pts: &[Vec2], step_px: f32, max_points: usize) -> Vec<Vec2> {
    if pts.len() < 2 {
        return pts.to_vec();
    }
    let total_len: f32 = pts.windows(2).map(|w| w[0].distance(w[1])).sum();
    if total_len <= 1e-4 {
        return pts.to_vec();
    }
    let min_step = total_len / (max_points.max(4) as f32);
    let step = step_px.max(min_step).max(0.5);

    let mut out = Vec::with_capacity(((total_len / step).ceil() as usize + 2).min(max_points + 2));
    out.push(pts[0]);
    let mut acc = 0.0_f32;
    for w in pts.windows(2) {
        let mut a = w[0];
        let b = w[1];
        let mut dist = a.distance(b);
        if dist <= 1e-4 {
            continue;
        }
        let dir = (b - a) * (1.0 / dist);
        while acc + dist >= step && out.len() < max_points {
            let need = step - acc;
            a = a + dir * need;
            out.push(a);
            dist -= need;
            acc = 0.0;
        }
        acc += dist;
    }
    if let (Some(&last), Some(&prev)) = (pts.last(), out.last())
        && last.distance(prev) > 0.35
    {
        out.push(last);
    }
    out
}

fn round_cap_arc(center: Vec2, from: Vec2, to: Vec2, steps: usize) -> Vec<Vec2> {
    let a1 = (from.y - center.y).atan2(from.x - center.x);
    let a2 = (to.y - center.y).atan2(to.x - center.x);
    let mut diff = a2 - a1;
    while diff > PI {
        diff -= TAU;
    }
    while diff < -PI {
        diff += TAU;
    }
    let r = from.distance(center);
    let mut out = Vec::with_capacity(steps.saturating_sub(1));
    for k in 1..steps {
        let a = a1 + diff * (k as f32 / steps as f32);
        out.push(Vec2::new(center.x + r * a.cos(), center.y + r * a.sin()));
    }
    out
}

/// Converts a single polyline pass into deterministic [`BrushGeometry`] for `brush`.
pub fn build_brush_geometry(
    pts: &[Vec2],
    base_width: f32,
    brush: StrokeBrush,
    seed: u64,
) -> BrushGeometry {
    if pts.len() < 2 || base_width <= 0.05 {
        return BrushGeometry::default();
    }
    match brush {
        StrokeBrush::Default => BrushGeometry {
            polygons: Vec::new(),
            polylines: vec![(pts.to_vec(), 1.0, 1.0)],
            dots: Vec::new(),
        },
        StrokeBrush::Marker => build_chisel_marker_geometry(pts, base_width),
        StrokeBrush::Crayon => build_crayon_geometry(pts, base_width, seed),
        StrokeBrush::OilPastel => build_oil_pastel_geometry(pts, base_width, seed),
    }
}

fn build_chisel_marker_geometry(pts: &[Vec2], base_width: f32) -> BrushGeometry {
    let dense = resample_polyline_uniform(pts, 3.0, 420);
    if dense.len() < 2 {
        return BrushGeometry::default();
    }
    let n = dense.len();
    let is_exact_closed = n >= 4 && dense[0].distance(dense[n - 1]) <= 1.2;

    let mut cum = Vec::with_capacity(n);
    cum.push(0.0_f32);
    for i in 1..n {
        cum.push(cum[i - 1] + dense[i].distance(dense[i - 1]));
    }
    let total_len = cum[n - 1].max(1e-4);

    // 40-degree chisel nib vector: horizontal strokes stay crisp/slimmer, verticals fuller.
    let nib_rad = (-40.0_f32).to_radians();
    let nib_x = nib_rad.cos();
    let nib_y = nib_rad.sin();

    let mut left = Vec::with_capacity(n);
    let mut right = Vec::with_capacity(n);
    let mut centers = Vec::with_capacity(n);
    for i in 0..n {
        let t = cum[i] / total_len;
        let (prev, next) = if is_exact_closed && (i == 0 || i == n - 1) {
            (dense[n - 2], dense[1])
        } else {
            (dense[i.saturating_sub(1)], dense[(i + 1).min(n - 1)])
        };
        let tangent = (next - prev).normalized();
        if tangent.length_sq() <= 1e-6 {
            continue;
        }
        let normal = tangent.perp();
        let cross = (tangent.x * nib_y - tangent.y * nib_x).abs();
        let (start_taper, end_taper) = if is_exact_closed {
            (1.0, 1.0)
        } else {
            let st = if t < 0.05 {
                0.78 + 0.22 * (t / 0.05)
            } else {
                1.0
            };
            let et = if t > 0.90 {
                1.0 - 0.35 * ((t - 0.90) / 0.10)
            } else {
                1.0
            };
            (st, et)
        };
        let hw = (base_width * 0.52 * (0.56 + 0.86 * cross) * start_taper * end_taper).max(0.25);
        centers.push(dense[i]);
        left.push(dense[i] + normal * hw);
        right.push(dense[i] - normal * hw);
    }
    let m = left.len();
    if m < 2 {
        return BrushGeometry::default();
    }

    // Split long or looping ribbons into non-self-intersecting chunks with a 1-segment overlap
    // so closed loops and hand-drawn overshoots never cancel out under even-odd polygon fill.
    let max_chunk = if m >= 16 { (m / 2).clamp(8, 48) } else { m };
    let mut polygons = Vec::new();
    let mut start = 0usize;
    while start < m - 1 {
        let end = (start + max_chunk).min(m - 1);
        let is_first_chunk = start == 0;
        let is_last_chunk = end == m - 1;

        let mut poly = Vec::with_capacity((end - start + 1) * 2 + 8);
        poly.extend_from_slice(&left[start..=end]);
        if is_last_chunk && !is_exact_closed {
            poly.extend(round_cap_arc(centers[end], left[end], right[end], 4));
        }
        for k in (start..=end).rev() {
            poly.push(right[k]);
        }
        if is_first_chunk && !is_exact_closed {
            poly.extend(round_cap_arc(centers[start], right[start], left[start], 4));
        }
        polygons.push((poly, 1.0));

        if is_last_chunk {
            break;
        }
        // Step back by 1 segment when possible to eliminate hairline AA seams between chunks.
        start = end.saturating_sub(1).max(start + 1);
    }

    BrushGeometry {
        polygons,
        polylines: Vec::new(),
        dots: Vec::new(),
    }
}

/// Stateless deterministic hash in `0.0..1.0` keyed by `(seed, tag, a, b)`.
/// Because it never consumes sequential RNG state, appending points during live drawing
/// never perturbs already-generated segments.
fn crayon_hash(seed: u64, tag: u64, a: u64, b: u64) -> f32 {
    let mut h = seed
        ^ tag.wrapping_mul(0x9e37_79b9_7f4a_7c15)
        ^ a.wrapping_mul(0xbf58_476d_1ce4_e5b9)
        ^ b.wrapping_mul(0x94d0_49bb_1331_11eb);
    h ^= h >> 30;
    h = h.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    h ^= h >> 27;
    h = h.wrapping_mul(0x94d0_49bb_1331_11eb);
    h ^= h >> 31;
    ((h >> 40) as f32) / ((1u64 << 24) as f32)
}

fn crayon_signed(seed: u64, tag: u64, a: u64, b: u64) -> f32 {
    crayon_hash(seed, tag, a, b) * 2.0 - 1.0
}

fn lattice_noise(ix: i64, iy: i64) -> f32 {
    let mut h = (ix as u64)
        .wrapping_mul(0x9e37_79b9_7f4a_7c15)
        .wrapping_add((iy as u64).wrapping_mul(0xbf58_476d_1ce4_e5b9))
        ^ 0x94d0_49bb_1331_11eb;
    h ^= h >> 30;
    h = h.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    h ^= h >> 27;
    h = h.wrapping_mul(0x94d0_49bb_1331_11eb);
    h ^= h >> 31;
    ((h >> 40) as f32) / ((1u64 << 24) as f32)
}

/// Smooth bilinearly-interpolated 2D value noise in `0.0..1.0`.
fn value_noise_2d(x: f32, y: f32) -> f32 {
    let ix = x.floor() as i64;
    let iy = y.floor() as i64;
    let fx = x - ix as f32;
    let fy = y - iy as f32;
    let ux = fx * fx * (3.0 - 2.0 * fx);
    let uy = fy * fy * (3.0 - 2.0 * fy);
    let n00 = lattice_noise(ix, iy);
    let n10 = lattice_noise(ix + 1, iy);
    let n01 = lattice_noise(ix, iy + 1);
    let n11 = lattice_noise(ix + 1, iy + 1);
    let nx0 = n00 + (n10 - n00) * ux;
    let nx1 = n01 + (n11 - n01) * ux;
    nx0 + (nx1 - nx0) * uy
}

/// Per-stroke rotated 2-octave paper-tooth sampler.
/// Rotating the noise lattice by a seed-derived angle eliminates periodic Moiré aliasing on
/// diagonal strokes, while the seed-derived phase offset lets overpainted strokes fill in pores.
struct PaperTooth {
    cos_a: f32,
    sin_a: f32,
    cos_b: f32,
    sin_b: f32,
    ox: f32,
    oy: f32,
    inv_fine: f32,
    inv_coarse: f32,
}

impl PaperTooth {
    fn new(seed: u64, base_width: f32) -> Self {
        let a = crayon_hash(seed, 1, 2, 0) * TAU;
        // Rotate the coarse octave by a golden-angle offset so the two lattices never align.
        let b = a + 2.399_963_1;
        let fine_cell = (base_width * 0.30).clamp(1.2, 2.4);
        let coarse_cell = fine_cell * 2.5;
        Self {
            cos_a: a.cos(),
            sin_a: a.sin(),
            cos_b: b.cos(),
            sin_b: b.sin(),
            ox: crayon_hash(seed, 1, 0, 0) * 32.0,
            oy: crayon_hash(seed, 1, 1, 0) * 32.0,
            inv_fine: 1.0 / fine_cell,
            inv_coarse: 1.0 / coarse_cell,
        }
    }

    fn sample(&self, p: Vec2) -> f32 {
        let fx = (p.x * self.cos_a - p.y * self.sin_a + self.ox) * self.inv_fine;
        let fy = (p.x * self.sin_a + p.y * self.cos_a + self.oy) * self.inv_fine;
        let cx = (p.x * self.cos_b - p.y * self.sin_b + self.ox * 0.5) * self.inv_coarse;
        let cy = (p.x * self.sin_b + p.y * self.cos_b + self.oy * 0.5) * self.inv_coarse;
        let fine = value_noise_2d(fx, fy);
        let coarse = value_noise_2d(cx, cy);
        let combined = fine * 0.65 + coarse * 0.35;
        ((combined - 0.5) * 1.55 + 0.5).clamp(0.0, 1.0)
    }
}

/// Dry wax crayon: deposits 3-tier opacity (`1.0 / 0.84 / 0.46`) pigment strips across transverse
/// lanes wherever stroke pressure overcomes rotated 2-octave value-noise paper tooth. Uncovered
/// pores remain true transparent negative space, so overpainting, fills, and SVG export compose
/// cleanly without background-colored cutouts.
fn build_crayon_geometry(pts: &[Vec2], base_width: f32, seed: u64) -> BrushGeometry {
    let step = (base_width * 0.28).clamp(0.85, 1.4);
    let dense = resample_polyline_uniform(pts, step, 640);
    if dense.len() < 2 {
        return BrushGeometry::default();
    }
    let n = dense.len();
    let is_exact_closed = n >= 4 && dense[0].distance(dense[n - 1]) <= 1.2;

    let mut tangents = Vec::with_capacity(n);
    let mut normals = Vec::with_capacity(n);
    let mut cum = Vec::with_capacity(n);
    cum.push(0.0_f32);
    for i in 1..n {
        cum.push(cum[i - 1] + dense[i].distance(dense[i - 1]));
    }
    let total_len = cum[n - 1].max(1e-4);

    for i in 0..n {
        let (prev, next) = if is_exact_closed && (i == 0 || i == n - 1) {
            (dense[n - 2], dense[1])
        } else {
            (dense[i.saturating_sub(1)], dense[(i + 1).min(n - 1)])
        };
        let t = (next - prev).normalized();
        let tangent = if t.length_sq() > 1e-6 {
            t
        } else {
            Vec2::new(1.0, 0.0)
        };
        tangents.push(tangent);
        normals.push(tangent.perp());
    }

    let tooth = PaperTooth::new(seed, base_width);
    let base_hw = (base_width * 0.84).max(1.0);
    let target_lane_w = (base_width * 0.24).clamp(0.82, 1.35);
    let lanes = ((2.0 * base_hw) / target_lane_w).ceil().clamp(3.0, 12.0) as usize;
    let lane_w = (2.0 * base_hw) / lanes as f32;
    let seam_pad = (lane_w * 0.08).min(0.18);
    let taper_len = (base_width * 1.4).clamp(4.0, 14.0);
    let pressure_phase = crayon_hash(seed, 3, 0, 0) * 64.0;
    // Thin strokes get a slight deposit boost so they keep waxy tonal variation without snapping.
    let thin_boost = (1.0 - ((base_width - 2.0).clamp(0.0, 4.0) / 4.0)) * 0.06;

    let mut pressures = Vec::with_capacity(n);
    for &arc in &cum {
        let slow = value_noise_2d(arc * 0.035 + pressure_phase, 0.5) * 0.18 - 0.09;
        let end_taper = if is_exact_closed {
            1.0
        } else {
            let start_t = (arc / taper_len).clamp(0.0, 1.0);
            let end_t = ((total_len - arc) / taper_len).clamp(0.0, 1.0);
            let t = start_t.min(end_t);
            0.92 + 0.08 * t
        };
        pressures.push((0.99 + slow + thin_boost) * end_taper);
    }

    // Tier opacity levels: 0 = uncovered pore, 1 = light glaze, 2 = medium wax, 3 = dense ridge.
    const TIER_OPS: [f32; 4] = [0.0, 0.46, 0.84, 1.0];

    // 1. Collect contiguous same-tier pigment runs per transverse lane; isolated single-sample
    // hits become small pigment flecks so outer-edge texture stays crisp.
    let mut dots = Vec::with_capacity(n / 2);
    let mut lane_runs: Vec<Vec<(usize, usize, u8)>> = Vec::with_capacity(lanes);

    for lane in 0..lanes {
        let u = -base_hw + (lane as f32 + 0.5) * lane_w;
        let u_norm = (u.abs() / base_hw).min(1.0);
        let edge = 1.0 - 0.55 * u_norm.powi(4);
        // Per-lane pressure bias produces natural along-stroke wax striations.
        let lane_bias = crayon_signed(seed, 2, lane as u64, 0) * 0.09;

        let mut runs = Vec::new();
        let mut active: Option<(usize, u8)> = None;
        let flush_run = |s: usize,
                         e: usize,
                         tier: u8,
                         runs: &mut Vec<(usize, usize, u8)>,
                         dots: &mut Vec<(Vec2, f32, f32)>| {
            if e > s {
                runs.push((s, e, tier));
            } else {
                let r = (lane_w * 0.48).clamp(0.45, 1.05);
                dots.push((dense[s] + normals[s] * u, r, TIER_OPS[tier as usize]));
            }
        };

        for i in 0..n {
            let world = dense[i] + normals[i] * u;
            let deposit = pressures[i] * edge + lane_bias;
            // Local breaks in the wax expose paper even inside a dense stroke.
            let grain = crayon_hash(
                seed,
                8,
                lane as u64,
                if is_exact_closed && i == n - 1 {
                    0
                } else {
                    i as u64
                },
            );
            let margin = deposit - tooth.sample(world) - 0.32 * grain.powi(8);
            let tier: u8 = if margin > 0.14 {
                3
            } else if margin > 0.04 {
                2
            } else if margin > -0.04 {
                1
            } else {
                0
            };

            match (tier, active) {
                (0, Some((s, t))) => {
                    flush_run(s, i - 1, t, &mut runs, &mut dots);
                    active = None;
                }
                (0, None) => {}
                (t, None) => active = Some((i, t)),
                (t, Some((s, cur))) if t != cur => {
                    // Overlap by 1 sample at tier transitions so adjacent opacity bands meet cleanly.
                    flush_run(s, i, cur, &mut runs, &mut dots);
                    active = Some((i, t));
                }
                _ => {}
            }
        }
        if let Some((s, t)) = active {
            flush_run(s, n - 1, t, &mut runs, &mut dots);
        }
        lane_runs.push(runs);
    }

    // 2. Merge identical `(s, e, tier)` runs across adjacent lanes into wider ribbons.
    struct MergedStrip {
        l0: usize,
        l1: usize,
        s: usize,
        e: usize,
        tier: u8,
    }
    let mut merged: Vec<MergedStrip> = Vec::new();
    for (lane, runs) in lane_runs.into_iter().enumerate() {
        for (s, e, tier) in runs {
            if let Some(strip) = merged
                .iter_mut()
                .rev()
                .find(|m| m.l1 + 1 == lane && m.s == s && m.e == e && m.tier == tier)
            {
                strip.l1 = lane;
            } else {
                merged.push(MergedStrip {
                    l0: lane,
                    l1: lane,
                    s,
                    e,
                    tier,
                });
            }
        }
    }

    // 3. Emit each merged strip as non-self-intersecting polygon chunks (lighter tiers first so
    // dense ridges paint cleanly on top).
    merged.sort_by_key(|m| m.tier);
    let mut polygons = Vec::with_capacity(merged.len());
    // Share each displaced vertex across opacity changes. Independent insets
    // on both sides of a transition would leave regular gaps across the stroke.
    let boundary = |k: usize, lane: usize, pad: f32| {
        let sample = if is_exact_closed && k == n - 1 { 0 } else { k };
        let u = -base_hw + lane as f32 * lane_w;
        let edge = (u / base_hw).powi(2).min(1.0);
        let noise = |tag| crayon_signed(seed, tag, lane as u64, sample as u64);
        let across = lane_w * (0.10 + 0.33 * edge) * noise(4);
        let along = if !is_exact_closed && (k == 0 || k == n - 1) {
            // Keep a broken, flat end across the width of the wax stick.
            let sign = if k == 0 { -1.0 } else { 1.0 };
            sign * lane_w * (0.38 + 0.36 * noise(5))
        } else {
            step * 0.19 * noise(5)
        };
        dense[k] + normals[k] * (u + across + pad) + tangents[k] * along
    };
    for strip in merged {
        let op = TIER_OPS[strip.tier as usize];
        let run_len = strip.e - strip.s;
        let max_chunk = if run_len >= 16 {
            (run_len / 2).clamp(8, 48)
        } else {
            run_len.max(1)
        };
        let mut c_start = strip.s;
        while c_start < strip.e {
            let c_end = (c_start + max_chunk).min(strip.e);
            let mut poly = Vec::with_capacity((c_end - c_start + 1) * 2);
            for k in c_start..=c_end {
                poly.push(boundary(k, strip.l1 + 1, seam_pad));
            }
            for k in (c_start..=c_end).rev() {
                poly.push(boundary(k, strip.l0, -seam_pad));
            }
            polygons.push((poly, op));

            if c_end == strip.e {
                break;
            }
            c_start = c_end.saturating_sub(1).max(c_start + 1);
        }
    }

    // 4. Fine wax crumbs scattered only on prominent paper ridges along
    // the outer margin (stateless per-point hash).
    for i in 0..n {
        let p = dense[i];
        let n_dir = normals[i];
        let t_dir = tangents[i];

        for (side_idx, side_sign) in [-1.0_f32, 1.0_f32].into_iter().enumerate() {
            let probe = p + n_dir * (side_sign * base_hw * 1.04);
            let ridge = tooth.sample(probe);
            let idx = (i as u64) * 2 + side_idx as u64;
            if ridge > 0.37 && crayon_hash(seed, 10, idx, 0) < 0.46 {
                let offset = side_sign * base_hw * (0.94 + 0.22 * crayon_hash(seed, 11, idx, 0));
                let center =
                    p + n_dir * offset + t_dir * (crayon_signed(seed, 12, idx, 0) * step * 0.45);
                let r =
                    (base_width * (0.07 + 0.09 * crayon_hash(seed, 13, idx, 0))).clamp(0.32, 0.90);
                let op = if ridge > 0.72 { 0.96 } else { 0.64 };
                dots.push((center, r, op));
                if crayon_hash(seed, 14, idx, 0) < 0.25 {
                    let c2 = center
                        + n_dir * (side_sign * r * (0.55 + 0.75 * crayon_hash(seed, 15, idx, 0)))
                        + t_dir * (crayon_signed(seed, 16, idx, 0) * r * 1.3);
                    let r2 = (r * (0.65 + 0.25 * crayon_hash(seed, 17, idx, 0))).max(0.24);
                    dots.push((c2, r2, 0.44));
                }
            }
        }
    }

    BrushGeometry {
        polygons,
        polylines: Vec::new(),
        dots,
    }
}

/// Rich, buttery oil pastel: chunky creamy body with gentle organic edge swell and a soft
/// painterly halo — smooth and rich rather than dry/crumbly.
fn build_oil_pastel_geometry(pts: &[Vec2], base_width: f32, seed: u64) -> BrushGeometry {
    let dense = resample_polyline_uniform(pts, 1.8, 512);
    if dense.len() < 2 {
        return BrushGeometry::default();
    }
    let n = dense.len();
    let is_exact_closed = n >= 4 && dense[0].distance(dense[n - 1]) <= 1.2;
    let mut rng = SeededRng::new(seed ^ 0x011a_57e1_9988_4321);

    let mut normals = Vec::with_capacity(n);
    for i in 0..n {
        let (prev, next) = if is_exact_closed && (i == 0 || i == n - 1) {
            (dense[n - 2], dense[1])
        } else {
            (dense[i.saturating_sub(1)], dense[(i + 1).min(n - 1)])
        };
        let t = (next - prev).normalized();
        let tangent = if t.length_sq() > 1e-6 {
            t
        } else {
            Vec2::new(1.0, 0.0)
        };
        normals.push(tangent.perp());
    }

    let base_hw = (base_width * 0.83).max(1.0);
    let phase_l = rng.range(0.0, TAU);
    let phase_r = rng.range(0.0, TAU);
    let mut core_l = Vec::with_capacity(n);
    let mut core_r = Vec::with_capacity(n);
    let mut halo_l = Vec::with_capacity(n);
    let mut halo_r = Vec::with_capacity(n);
    // Anchor pressure to distance so extending the stroke keeps earlier marks stable.
    let mut arc = vec![0.0_f32];
    for pair in dense.windows(2) {
        arc.push(arc[arc.len() - 1] + pair[0].distance(pair[1]));
    }
    for i in 0..n {
        let d = arc[i];
        let end_scale = if is_exact_closed {
            1.0
        } else {
            0.84 + 0.16 * (d.min(arc[n - 1] - d) / (2.0 * base_hw)).min(1.0)
        };
        let swell = |phase| {
            0.88 + 0.22 * value_noise_2d(d * 0.065, phase)
                + 0.12 * (value_noise_2d(d * 0.38, phase + 7.0) - 0.5)
        };
        let swell_l = swell(phase_l);
        let swell_r = swell(phase_r);
        let l_hw = (base_hw * end_scale * swell_l).max(0.45);
        let r_hw = (base_hw * end_scale * swell_r).max(0.45);
        core_l.push(dense[i] + normals[i] * l_hw);
        core_r.push(dense[i] - normals[i] * r_hw);
        halo_l.push(dense[i] + normals[i] * (l_hw * rng.range(1.03, 1.21)));
        halo_r.push(dense[i] - normals[i] * (r_hw * rng.range(1.03, 1.21)));
    }
    if is_exact_closed {
        core_l[n - 1] = core_l[0];
        core_r[n - 1] = core_r[0];
        halo_l[n - 1] = halo_l[0];
        halo_r[n - 1] = halo_r[0];
    }

    let max_chunk = if n >= 16 { (n / 2).clamp(8, 48) } else { n };
    let mut polygons = Vec::new();
    for (left, right, alpha) in [(&halo_l, &halo_r, 0.32_f32), (&core_l, &core_r, 0.77_f32)] {
        let mut start = 0usize;
        while start < n - 1 {
            let end = (start + max_chunk).min(n - 1);
            let is_first = start == 0;
            let is_last = end == n - 1;

            let mut poly = Vec::with_capacity((end - start + 1) * 2 + 8);
            poly.extend_from_slice(&left[start..=end]);
            if is_last && !is_exact_closed {
                poly.extend(round_cap_arc(dense[end], left[end], right[end], 4));
            }
            for k in (start..=end).rev() {
                poly.push(right[k]);
            }
            if is_first && !is_exact_closed {
                poly.extend(round_cap_arc(dense[start], right[start], left[start], 4));
            }
            polygons.push((poly, alpha));

            if is_last {
                break;
            }
            start = end.saturating_sub(1).max(start + 1);
        }
    }

    // Broken, tapered deposits follow the local normal. Outer deposits
    // spill past the body while the inner ones leave narrow lighter channels.
    let mut drag = SeededRng::new(seed ^ 0x82de_b471);
    for lane in [-0.94_f32, -0.48, 0.04, 0.51, 0.95] {
        let mut start = drag.range(0.0, 4.0) as usize;
        while start + 2 < n {
            let length = drag.range(5.0, 16.0) as usize;
            let end = (start + length).min(n - 1);
            let offset = lane + drag.signed() * 0.09;
            let width = drag.range(0.14, 0.31);
            let vertex = |k: usize, side: f32| {
                let t = (k - start) as f32 / length as f32;
                let half = width * (4.0 * t * (1.0 - t)).sqrt();
                let axis = (core_l[k] - core_r[k]) * 0.5;
                dense[k] + axis * (offset + side * half)
            };
            let mut ribbon = Vec::with_capacity(2 * length);
            ribbon.extend((start..=end).map(|k| vertex(k, 1.0)));
            ribbon.extend(
                (start + 1..=end)
                    .rev()
                    .filter(|&k| k != start + length)
                    .map(|k| vertex(k, -1.0)),
            );
            polygons.push((ribbon, drag.range(0.52, 0.94)));
            start = end + drag.range(1.0, 4.0) as usize;
        }
    }

    BrushGeometry {
        polygons,
        polylines: Vec::new(),
        dots: Vec::new(),
    }
}

// ---------------------------------------------------------------------------
// Analytical Shape Clipping & Deterministic Pattern Fill Geometry
// ---------------------------------------------------------------------------

/// Pure fill texture geometry shared by GPUI and SVG exporters for patterned [`FillStyle`]s
/// (`Hatch`, `CrossHatch`, `Dots`, `Zigzag`, `Marker`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FillGeometry {
    /// Polylines to stroke in the element's semantic stroke color.
    pub strokes: Vec<Vec<Vec2>>,
    /// Stroke width (px) for `strokes`.
    pub stroke_width: f32,
    /// Relative alpha multiplier (`0.0..=1.0`) combined with `element.style.opacity`.
    pub alpha: f32,
    /// Filled dots `(center, radius)` for [`FillStyle::Dots`].
    pub dots: Vec<(Vec2, f32)>,
}

/// Generates deterministic clipped fill geometry for patterned [`FillStyle`]s.
///
/// Returns an empty [`FillGeometry`] for solid/non-patterned fill styles (`None`, `Tint`, `Card`,
/// `Solid`) and non-fillable element kinds (`Freehand`, `Connector`, `Text`).
pub fn generate_fill_geometry(el: &CanvasElement, feel: StrokeFeel) -> FillGeometry {
    if !el.kind.is_fillable() {
        return FillGeometry::default();
    }
    let bounds = element_bounds(el);
    if bounds.w <= 1.0 || bounds.h <= 1.0 {
        return FillGeometry::default();
    }
    let inset = el.style.stroke_width.px() * 0.5;

    match el.style.fill {
        FillStyle::None | FillStyle::Tint | FillStyle::Card | FillStyle::Solid => {
            FillGeometry::default()
        }
        FillStyle::Hatch => {
            let strokes = generate_hatch_lines(&el.kind, bounds, inset, 8.0, 45.0, el.id, feel);
            FillGeometry {
                strokes,
                stroke_width: 1.25,
                alpha: 0.55,
                dots: Vec::new(),
            }
        }
        FillStyle::CrossHatch => {
            let mut strokes =
                generate_hatch_lines(&el.kind, bounds, inset, 9.0, 45.0, el.id ^ 0x1111, feel);
            strokes.extend(generate_hatch_lines(
                &el.kind,
                bounds,
                inset,
                9.0,
                135.0,
                el.id ^ 0x2222,
                feel,
            ));
            FillGeometry {
                strokes,
                stroke_width: 1.15,
                alpha: 0.48,
                dots: Vec::new(),
            }
        }
        FillStyle::Dots => {
            let dots = generate_dots(&el.kind, bounds, inset + 1.4, 7.0, el.id, feel);
            FillGeometry {
                strokes: Vec::new(),
                stroke_width: 0.0,
                alpha: 0.55,
                dots,
            }
        }
        FillStyle::Zigzag => {
            let strokes = generate_zigzag(&el.kind, bounds, inset + 0.8, 8.5, el.id, feel);
            FillGeometry {
                strokes,
                stroke_width: 1.6,
                alpha: 0.55,
                dots: Vec::new(),
            }
        }
        FillStyle::Marker => {
            let marker_w = (bounds.h * 0.35).clamp(4.0, 11.0);
            let marker_inset = inset + marker_w * 0.45;
            let strokes = generate_marker(&el.kind, bounds, marker_inset, marker_w, el.id, feel);
            FillGeometry {
                strokes,
                stroke_width: marker_w,
                alpha: 0.28,
                dots: Vec::new(),
            }
        }
    }
}

fn generate_hatch_lines(
    kind: &ElementKind,
    bounds: RectF,
    inset: f32,
    spacing: f32,
    angle_deg: f32,
    seed: u64,
    feel: StrokeFeel,
) -> Vec<Vec<Vec2>> {
    let rad = angle_deg.to_radians();
    let dir = Vec2::new(rad.cos(), rad.sin());
    let perp = dir.perp();
    let center = bounds.center();
    let diag = (bounds.w * bounds.w + bounds.h * bounds.h).sqrt() * 0.55 + spacing;
    let count = ((diag * 2.0) / spacing).ceil() as i32;
    let mut rng = SeededRng::new(seed ^ 0x44aa_bbcc_dd00_1234);

    let mut strokes = Vec::new();
    for i in -count..=count {
        let jitter_off = if feel == StrokeFeel::Sketch {
            rng.signed() * (spacing * 0.14)
        } else {
            0.0
        };
        let base = center + perp * (i as f32 * spacing + jitter_off);
        let a = base - dir * diag;
        let b = base + dir * diag;
        let Some((p0, p1)) = clip_segment_to_kind(kind, inset, a, b) else {
            continue;
        };
        if p0.distance(p1) < 1.5 {
            continue;
        }
        if feel == StrokeFeel::Sketch {
            let bow = rng.signed() * 1.4;
            let mid = p0.lerp(p1, rng.range(0.42, 0.58)) + perp * bow;
            strokes.push(sample_quad_bezier(p0, mid, p1, 6));
        } else {
            strokes.push(vec![p0, p1]);
        }
    }
    strokes
}

fn generate_dots(
    kind: &ElementKind,
    bounds: RectF,
    inset: f32,
    spacing: f32,
    seed: u64,
    feel: StrokeFeel,
) -> Vec<(Vec2, f32)> {
    let mut rng = SeededRng::new(seed ^ 0x7711_8822_9933_aa44);
    let mut dots = Vec::new();
    let start_x = bounds.x + spacing * 0.5;
    let start_y = bounds.y + spacing * 0.5;
    let cols = ((bounds.w / spacing).ceil() as usize).min(200);
    let rows = ((bounds.h / spacing).ceil() as usize).min(200);

    for row in 0..rows {
        let stagger = if row % 2 == 1 && feel == StrokeFeel::Sketch {
            spacing * 0.35
        } else {
            0.0
        };
        for col in 0..cols {
            let mut p = Vec2::new(
                start_x + col as f32 * spacing + stagger,
                start_y + row as f32 * spacing,
            );
            let r = if feel == StrokeFeel::Sketch {
                p.x += rng.signed() * (spacing * 0.24);
                p.y += rng.signed() * (spacing * 0.24);
                rng.range(0.95, 1.55)
            } else {
                1.2
            };
            if point_in_kind(kind, inset, p) {
                dots.push((p, r));
            }
        }
    }
    dots
}

fn generate_zigzag(
    kind: &ElementKind,
    bounds: RectF,
    inset: f32,
    spacing: f32,
    seed: u64,
    feel: StrokeFeel,
) -> Vec<Vec<Vec2>> {
    let angle_rad = 45.0f32.to_radians();
    let dir = Vec2::new(angle_rad.cos(), angle_rad.sin());
    let perp = dir.perp();
    let center = bounds.center();
    let diag = (bounds.w * bounds.w + bounds.h * bounds.h).sqrt() * 0.55 + spacing;
    let count = ((diag * 2.0) / spacing).ceil() as i32;
    let mut rng = SeededRng::new(seed ^ 0x9988_7766_5544_3322);

    let mut segments: Vec<(Vec2, Vec2)> = Vec::new();
    for i in -count..=count {
        let off = i as f32 * spacing
            + if feel == StrokeFeel::Sketch {
                rng.signed() * 1.1
            } else {
                0.0
            };
        let base = center + perp * off;
        let a = base - dir * diag;
        let b = base + dir * diag;
        if let Some((p0, p1)) = clip_segment_to_kind(kind, inset, a, b)
            && p0.distance(p1) >= 1.5
        {
            segments.push((p0, p1));
        }
    }
    if segments.is_empty() {
        return Vec::new();
    }

    let mut path = Vec::with_capacity(segments.len() * 3);
    for (idx, (a, b)) in segments.into_iter().enumerate() {
        let (start, end) = if idx % 2 == 0 { (a, b) } else { (b, a) };
        if idx == 0 {
            path.push(start);
        } else {
            // Smoothly connect back-and-forth without leaving the convex shape.
            path.push(start);
        }
        if feel == StrokeFeel::Sketch {
            let mid = start.lerp(end, 0.5) + perp * (rng.signed() * 1.1);
            path.push(mid);
        }
        path.push(end);
    }
    vec![path]
}

fn generate_marker(
    kind: &ElementKind,
    bounds: RectF,
    inset: f32,
    marker_w: f32,
    seed: u64,
    feel: StrokeFeel,
) -> Vec<Vec<Vec2>> {
    let angle_rad = (-6.0f32).to_radians();
    let dir = Vec2::new(angle_rad.cos(), angle_rad.sin());
    let perp = dir.perp();
    let center = bounds.center();
    let spacing = (marker_w * 0.78).max(3.5);
    let diag = (bounds.w * bounds.w + bounds.h * bounds.h).sqrt() * 0.55 + spacing;
    let count = ((diag * 2.0) / spacing).ceil() as i32;
    let mut rng = SeededRng::new(seed ^ 0x1357_2468_ace0_bdf1);

    let mut strokes = Vec::new();
    for i in -count..=count {
        let off = i as f32 * spacing + rng.signed() * 0.8;
        let base = center + perp * off;
        let a = base - dir * diag;
        let b = base + dir * diag;
        let Some((p0, p1)) = clip_segment_to_kind(kind, inset, a, b) else {
            continue;
        };
        if p0.distance(p1) < 1.0 {
            continue;
        }
        if feel == StrokeFeel::Sketch {
            let mid = p0.lerp(p1, rng.range(0.4, 0.6)) + perp * (rng.signed() * 1.3);
            strokes.push(sample_quad_bezier(p0, mid, p1, 6));
        } else {
            strokes.push(vec![p0, p1]);
        }
    }
    strokes
}

fn point_in_kind(kind: &ElementKind, inset: f32, p: Vec2) -> bool {
    match kind {
        ElementKind::Rect {
            origin,
            size,
            radius,
        } => {
            let r = RectF::new(origin.x, origin.y, size.x, size.y).normalized();
            if r.w <= 2.0 * inset || r.h <= 2.0 * inset {
                return false;
            }
            let inner = RectF::new(
                r.x + inset,
                r.y + inset,
                r.w - 2.0 * inset,
                r.h - 2.0 * inset,
            );
            let rad = (radius.px().min(r.w * 0.5).min(r.h * 0.5) - inset).max(0.0);
            point_in_rounded_rect(inner, rad, p)
        }
        ElementKind::Ellipse { origin, size } => {
            let r = RectF::new(origin.x, origin.y, size.x, size.y).normalized();
            let rx = r.w * 0.5 - inset;
            let ry = r.h * 0.5 - inset;
            if rx <= 0.5 || ry <= 0.5 {
                return false;
            }
            let c = r.center();
            ((p.x - c.x) / rx).powi(2) + ((p.y - c.y) / ry).powi(2) <= 1.0
        }
        ElementKind::Diamond { origin, size } => {
            let r = RectF::new(origin.x, origin.y, size.x, size.y).normalized();
            let rx = r.w * 0.5 - inset * 1.4;
            let ry = r.h * 0.5 - inset * 1.4;
            if rx <= 0.5 || ry <= 0.5 {
                return false;
            }
            let c = r.center();
            (p.x - c.x).abs() / rx + (p.y - c.y).abs() / ry <= 1.0
        }
        _ => false,
    }
}

fn clip_segment_to_kind(kind: &ElementKind, inset: f32, a: Vec2, b: Vec2) -> Option<(Vec2, Vec2)> {
    match kind {
        ElementKind::Rect {
            origin,
            size,
            radius,
        } => {
            let r = RectF::new(origin.x, origin.y, size.x, size.y).normalized();
            if r.w <= 2.0 * inset || r.h <= 2.0 * inset {
                return None;
            }
            let inner = RectF::new(
                r.x + inset,
                r.y + inset,
                r.w - 2.0 * inset,
                r.h - 2.0 * inset,
            );
            let rad = (radius.px().min(r.w * 0.5).min(r.h * 0.5) - inset).max(0.0);
            clip_segment_to_rounded_rect(inner, rad, a, b)
        }
        ElementKind::Ellipse { origin, size } => {
            let r = RectF::new(origin.x, origin.y, size.x, size.y).normalized();
            let rx = r.w * 0.5 - inset;
            let ry = r.h * 0.5 - inset;
            if rx <= 0.5 || ry <= 0.5 {
                return None;
            }
            clip_segment_to_ellipse(r.center(), rx, ry, a, b)
        }
        ElementKind::Diamond { origin, size } => {
            let r = RectF::new(origin.x, origin.y, size.x, size.y).normalized();
            let rx = r.w * 0.5 - inset * 1.4;
            let ry = r.h * 0.5 - inset * 1.4;
            if rx <= 0.5 || ry <= 0.5 {
                return None;
            }
            let c = r.center();
            let inner = RectF::new(c.x - rx, c.y - ry, rx * 2.0, ry * 2.0);
            clip_segment_to_diamond(inner, a, b)
        }
        _ => None,
    }
}

/// Liang-Barsky clipping of segment `(a, b)` to AABB `r`, returning parameter range `(t0, t1)`.
fn clip_segment_to_aabb(r: RectF, a: Vec2, b: Vec2) -> Option<(f32, f32)> {
    let r = r.normalized();
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    let mut t0 = 0.0f32;
    let mut t1 = 1.0f32;
    let edges = [
        (-dx, a.x - r.x),
        (dx, r.x + r.w - a.x),
        (-dy, a.y - r.y),
        (dy, r.y + r.h - a.y),
    ];
    for (p, q) in edges {
        if p.abs() <= 1e-12 {
            if q < 0.0 {
                return None;
            }
        } else {
            let t = q / p;
            if p < 0.0 {
                if t > t1 {
                    return None;
                }
                if t > t0 {
                    t0 = t;
                }
            } else {
                if t < t0 {
                    return None;
                }
                if t < t1 {
                    t1 = t;
                }
            }
        }
    }
    if t0 <= t1 { Some((t0, t1)) } else { None }
}

fn clip_segment_to_rounded_rect(r: RectF, radius: f32, a: Vec2, b: Vec2) -> Option<(Vec2, Vec2)> {
    let (mut t0, mut t1) = clip_segment_to_aabb(r, a, b)?;
    let rad = radius.min(r.w * 0.5).min(r.h * 0.5).max(0.0);
    if rad <= 1e-4 {
        return Some((a.lerp(b, t0), a.lerp(b, t1)));
    }
    let d = b - a;
    let corners = [
        // (corner_center, x_sign, y_sign) where quadrant is x_sign * (x - cx) >= 0 && y_sign * (y - cy) >= 0
        (Vec2::new(r.x + rad, r.y + rad), -1.0f32, -1.0f32),
        (Vec2::new(r.x + r.w - rad, r.y + rad), 1.0, -1.0),
        (Vec2::new(r.x + r.w - rad, r.y + r.h - rad), 1.0, 1.0),
        (Vec2::new(r.x + rad, r.y + r.h - rad), -1.0, 1.0),
    ];
    for (center, sx, sy) in corners {
        // Find parameter sub-interval [qa, qb] within [t0, t1] where point lies in this corner quadrant.
        let mut qa = t0;
        let mut qb = t1;
        let half_planes = [
            (sx * d.x, sx * (a.x - center.x)),
            (sy * d.y, sy * (a.y - center.y)),
        ];
        let mut enters_quadrant = true;
        for (slope, offset) in half_planes {
            // Require slope * t + offset >= 0
            if slope.abs() <= 1e-12 {
                if offset < 0.0 {
                    enters_quadrant = false;
                    break;
                }
            } else {
                let bound = -offset / slope;
                if slope > 0.0 {
                    qa = qa.max(bound);
                } else {
                    qb = qb.min(bound);
                }
            }
        }
        if !enters_quadrant || qa > qb {
            continue;
        }
        // Solve |(a + t*d) - center|^2 <= rad^2
        let f = a - center;
        let aq = d.dot(d);
        if aq <= 1e-12 {
            if f.length_sq() > rad * rad {
                return None;
            }
            continue;
        }
        let bq = 2.0 * f.dot(d);
        let cq = f.dot(f) - rad * rad;
        let disc = bq * bq - 4.0 * aq * cq;
        if disc < 0.0 {
            return None;
        }
        let sqrt_disc = disc.sqrt();
        let c0 = (-bq - sqrt_disc) / (2.0 * aq);
        let c1 = (-bq + sqrt_disc) / (2.0 * aq);
        if c1 < qa || c0 > qb {
            return None;
        }
        if qa < c0 {
            t0 = t0.max(c0);
        }
        if c1 < qb {
            t1 = t1.min(c1);
        }
        if t0 > t1 {
            return None;
        }
    }
    Some((a.lerp(b, t0), a.lerp(b, t1)))
}

fn clip_segment_to_ellipse(
    center: Vec2,
    rx: f32,
    ry: f32,
    a: Vec2,
    b: Vec2,
) -> Option<(Vec2, Vec2)> {
    let na = Vec2::new((a.x - center.x) / rx, (a.y - center.y) / ry);
    let nb = Vec2::new((b.x - center.x) / rx, (b.y - center.y) / ry);
    let d = nb - na;
    let aq = d.dot(d);
    if aq <= 1e-12 {
        return (na.length_sq() <= 1.0).then_some((a, b));
    }
    let bq = 2.0 * na.dot(d);
    let cq = na.dot(na) - 1.0;
    let disc = bq * bq - 4.0 * aq * cq;
    if disc < 0.0 {
        return None;
    }
    let sqrt_disc = disc.sqrt();
    let t0 = ((-bq - sqrt_disc) / (2.0 * aq)).max(0.0);
    let t1 = ((-bq + sqrt_disc) / (2.0 * aq)).min(1.0);
    if t0 <= t1 {
        Some((a.lerp(b, t0), a.lerp(b, t1)))
    } else {
        None
    }
}

fn clip_segment_to_diamond(r: RectF, a: Vec2, b: Vec2) -> Option<(Vec2, Vec2)> {
    let c = r.center();
    let rx = r.w * 0.5;
    let ry = r.h * 0.5;
    if rx <= 1e-4 || ry <= 1e-4 {
        return None;
    }
    let d = b - a;
    let mut t0 = 0.0f32;
    let mut t1 = 1.0f32;
    // 4 half-planes: (+/-)(x-cx)/rx + (+/-)(y-cy)/ry <= 1
    let normals = [
        (1.0 / rx, 1.0 / ry),
        (1.0 / rx, -1.0 / ry),
        (-1.0 / rx, 1.0 / ry),
        (-1.0 / rx, -1.0 / ry),
    ];
    for (nx, ny) in normals {
        let slope = nx * d.x + ny * d.y;
        let rhs = 1.0 - (nx * (a.x - c.x) + ny * (a.y - c.y));
        if slope.abs() <= 1e-12 {
            if rhs < 0.0 {
                return None;
            }
        } else {
            let t = rhs / slope;
            if slope > 0.0 {
                t1 = t1.min(t);
            } else {
                t0 = t0.max(t);
            }
            if t0 > t1 {
                return None;
            }
        }
    }
    Some((a.lerp(b, t0), a.lerp(b, t1)))
}

// ============================================================================
// Grid snapping and shape edge/vertex connector snapping
// ============================================================================

/// Rounds a scalar coordinate to the nearest multiple of `step`.
pub fn snap_scalar(value: f32, step: f32) -> f32 {
    if !value.is_finite() || !step.is_finite() || step <= 0.0 {
        return value;
    }
    (value / step).round() * step
}

/// Snaps a 2D point to the nearest grid intersection of spacing `step`.
pub fn snap_point(point: Vec2, step: f32) -> Vec2 {
    Vec2::new(snap_scalar(point.x, step), snap_scalar(point.y, step))
}

/// Snaps a rectangle's origin and size to `step`, enforcing at least `min_size` on each axis.
pub fn snap_rect(rect: RectF, step: f32, min_size: f32) -> RectF {
    let min_dim = min_size.max(MIN_SHAPE_SIZE);
    let x = snap_scalar(rect.x, step);
    let y = snap_scalar(rect.y, step);
    let right = snap_scalar(rect.right(), step);
    let bottom = snap_scalar(rect.bottom(), step);
    let w = (right - x).max(min_dim);
    let h = (bottom - y).max(min_dim);
    RectF::new(x, y, w, h)
}

/// Result of snapping a connector endpoint onto a shape's vertex, midpoint, or edge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ConnectorSnap {
    /// Snapped world-space coordinates on the target shape boundary.
    pub point: Vec2,
    /// Persistent binding referencing the target element and normalized anchor.
    pub binding: ConnectorBinding,
    /// `true` when snapped to a discrete vertex or edge midpoint, `false` for a continuous edge.
    pub is_vertex: bool,
}

/// Returns the 8 key snap points (4 vertices/cardinals + 4 edge midpoints/diagonals) for a shape.
/// Non-shape elements (freehand, connector, text) return an empty vector.
pub fn shape_snap_points(el: &CanvasElement) -> Vec<Vec2> {
    match &el.kind {
        ElementKind::Rect { origin, size, .. }
        | ElementKind::NoteCard { origin, size, .. }
        | ElementKind::TextCard { origin, size, .. } => {
            let r = RectF::new(origin.x, origin.y, size.x, size.y).normalized();
            let c = r.center();
            vec![
                // 0..4: four corners (vertices)
                Vec2::new(r.left(), r.top()),
                Vec2::new(r.right(), r.top()),
                Vec2::new(r.right(), r.bottom()),
                Vec2::new(r.left(), r.bottom()),
                // 4..8: four edge midpoints
                Vec2::new(c.x, r.top()),
                Vec2::new(r.right(), c.y),
                Vec2::new(c.x, r.bottom()),
                Vec2::new(r.left(), c.y),
            ]
        }
        ElementKind::Diamond { origin, size } => {
            let r = RectF::new(origin.x, origin.y, size.x, size.y);
            let c = r.center();
            let top = Vec2::new(c.x, r.top());
            let right = Vec2::new(r.right(), c.y);
            let bottom = Vec2::new(c.x, r.bottom());
            let left = Vec2::new(r.left(), c.y);
            vec![
                // 0..4: four vertices (N, E, S, W)
                top,
                right,
                bottom,
                left,
                // 4..8: four slanted edge midpoints
                top.lerp(right, 0.5),
                right.lerp(bottom, 0.5),
                bottom.lerp(left, 0.5),
                left.lerp(top, 0.5),
            ]
        }
        ElementKind::Ellipse { origin, size } => {
            let r = RectF::new(origin.x, origin.y, size.x, size.y);
            let c = r.center();
            let rx = r.w * 0.5;
            let ry = r.h * 0.5;
            let diag = std::f32::consts::FRAC_1_SQRT_2;
            vec![
                // 0..4: four cardinal points (N, E, S, W)
                Vec2::new(c.x, r.top()),
                Vec2::new(r.right(), c.y),
                Vec2::new(c.x, r.bottom()),
                Vec2::new(r.left(), c.y),
                // 4..8: four 45-degree perimeter points
                Vec2::new(c.x + rx * diag, c.y - ry * diag),
                Vec2::new(c.x + rx * diag, c.y + ry * diag),
                Vec2::new(c.x - rx * diag, c.y + ry * diag),
                Vec2::new(c.x - rx * diag, c.y - ry * diag),
            ]
        }
        ElementKind::Freehand { .. }
        | ElementKind::Highlighter { .. }
        | ElementKind::Connector { .. }
        | ElementKind::Text { .. }
        | ElementKind::Image { .. } => Vec::new(),
    }
}

fn shape_edges(el: &CanvasElement) -> Option<[(Vec2, Vec2); 4]> {
    match &el.kind {
        ElementKind::Rect { origin, size, .. }
        | ElementKind::NoteCard { origin, size, .. }
        | ElementKind::TextCard { origin, size, .. } => {
            let r = RectF::new(origin.x, origin.y, size.x, size.y).normalized();
            let nw = Vec2::new(r.left(), r.top());
            let ne = Vec2::new(r.right(), r.top());
            let se = Vec2::new(r.right(), r.bottom());
            let sw = Vec2::new(r.left(), r.bottom());
            Some([(nw, ne), (ne, se), (se, sw), (sw, nw)])
        }
        ElementKind::Diamond { origin, size } => {
            let r = RectF::new(origin.x, origin.y, size.x, size.y);
            let c = r.center();
            let n = Vec2::new(c.x, r.top());
            let e = Vec2::new(r.right(), c.y);
            let s = Vec2::new(c.x, r.bottom());
            let w = Vec2::new(r.left(), c.y);
            Some([(n, e), (e, s), (s, w), (w, n)])
        }
        _ => None,
    }
}

/// Resolves a normalized [`ShapeAnchor`] on `el` into its current world-space coordinates.
pub fn resolve_anchor(el: &CanvasElement, anchor: ShapeAnchor) -> Option<Vec2> {
    match anchor {
        ShapeAnchor::Point { index } => shape_snap_points(el).get(index as usize).copied(),
        ShapeAnchor::Edge { edge, t } => {
            let t_clamped = if t.is_finite() {
                t.clamp(0.0, 1.0)
            } else {
                0.0
            };
            if let Some(edges) = shape_edges(el) {
                let (a, b) = *edges.get(edge as usize)?;
                return Some(a.lerp(b, t_clamped));
            }
            if let ElementKind::Ellipse { origin, size } = &el.kind {
                let r = RectF::new(origin.x, origin.y, size.x, size.y);
                let c = r.center();
                let theta = t_clamped * TAU;
                return Some(Vec2::new(
                    c.x + r.w * 0.5 * theta.cos(),
                    c.y + r.h * 0.5 * theta.sin(),
                ));
            }
            None
        }
    }
}

/// Projects `point` onto segment `a -> b`, returning `(projected_point, t_in_0_1, distance)`.
fn project_to_segment(point: Vec2, a: Vec2, b: Vec2) -> (Vec2, f32, f32) {
    let ab = b - a;
    let len_sq = ab.length_sq();
    if len_sq <= 1e-8 {
        return (a, 0.0, point.distance(a));
    }
    let t = ((point - a).dot(ab) / len_sq).clamp(0.0, 1.0);
    let proj = a.lerp(b, t);
    (proj, t, point.distance(proj))
}

/// Finds the closest point on an ellipse perimeter using coarse angular search + local refinement.
fn closest_point_on_ellipse(point: Vec2, origin: Vec2, size: Vec2) -> Option<(Vec2, f32, f32)> {
    let rx = size.x * 0.5;
    let ry = size.y * 0.5;
    if rx <= 1e-4 || ry <= 1e-4 {
        return None;
    }
    let cx = origin.x + rx;
    let cy = origin.y + ry;
    // Initial angle estimate from scaled direction + coarse 36-sample search for eccentric ellipses.
    let mut best_theta = ((point.y - cy) / ry).atan2((point.x - cx) / rx);
    if !best_theta.is_finite() {
        best_theta = 0.0;
    }
    let eval = |th: f32| {
        let p = Vec2::new(cx + rx * th.cos(), cy + ry * th.sin());
        (p, point.distance_sq(p))
    };
    let (mut best_p, mut best_d2) = eval(best_theta);
    let samples = 36;
    for i in 0..samples {
        let th = (i as f32 / samples as f32) * TAU;
        let (p, d2) = eval(th);
        if d2 < best_d2 {
            best_d2 = d2;
            best_theta = th;
            best_p = p;
        }
    }
    // Golden-section / bisection refinement around best_theta.
    let mut step = TAU / (samples as f32);
    for _ in 0..10 {
        step *= 0.5;
        for cand in [best_theta - step, best_theta + step] {
            let (p, d2) = eval(cand);
            if d2 < best_d2 {
                best_d2 = d2;
                best_theta = cand;
                best_p = p;
            }
        }
    }
    let norm_t = best_theta.rem_euclid(TAU) / TAU;
    Some((best_p, norm_t, best_d2.sqrt()))
}

/// Snaps a connector endpoint `point` to the closest vertex/midpoint or edge of any shape in `doc`.
///
/// Key vertices and edge midpoints within `vertex_radius` take priority over generic edge points
/// within `edge_radius`.
pub fn snap_connector_to_shapes(
    doc: &CanvasDoc,
    point: Vec2,
    exclude_id: Option<u64>,
    vertex_radius: f32,
    edge_radius: f32,
) -> Option<ConnectorSnap> {
    let mut best_vertex: Option<(f32, ConnectorSnap)> = None;
    let mut best_edge: Option<(f32, ConnectorSnap)> = None;

    for el in doc.elements.iter().rev() {
        if exclude_id == Some(el.id) || (!el.kind.is_fillable() && !el.kind.is_card()) {
            continue;
        }
        // Quick AABB reject with generous margin.
        let margin = vertex_radius.max(edge_radius) + 2.0;
        let bounds = element_bounds(el).expand(margin);
        if !bounds.contains_point(point) {
            continue;
        }

        // 1. Check discrete vertices and edge midpoints first.
        for (idx, pt) in shape_snap_points(el).into_iter().enumerate() {
            let d = point.distance(pt);
            if d <= vertex_radius && best_vertex.as_ref().is_none_or(|(bd, _)| d < *bd) {
                best_vertex = Some((
                    d,
                    ConnectorSnap {
                        point: pt,
                        binding: ConnectorBinding {
                            element_id: el.id,
                            anchor: ShapeAnchor::Point { index: idx as u8 },
                        },
                        is_vertex: true,
                    },
                ));
            }
        }

        // 2. Check continuous edges.
        if let Some(edges) = shape_edges(el) {
            for (edge_idx, (a, b)) in edges.into_iter().enumerate() {
                let (proj, t, d) = project_to_segment(point, a, b);
                if d <= edge_radius && best_edge.as_ref().is_none_or(|(bd, _)| d < *bd) {
                    best_edge = Some((
                        d,
                        ConnectorSnap {
                            point: proj,
                            binding: ConnectorBinding {
                                element_id: el.id,
                                anchor: ShapeAnchor::Edge {
                                    edge: edge_idx as u8,
                                    t,
                                },
                            },
                            is_vertex: false,
                        },
                    ));
                }
            }
        } else if let ElementKind::Ellipse { origin, size } = &el.kind
            && let Some((proj, norm_t, d)) = closest_point_on_ellipse(point, *origin, *size)
            && d <= edge_radius
            && best_edge.as_ref().is_none_or(|(bd, _)| d < *bd)
        {
            best_edge = Some((
                d,
                ConnectorSnap {
                    point: proj,
                    binding: ConnectorBinding {
                        element_id: el.id,
                        anchor: ShapeAnchor::Edge { edge: 0, t: norm_t },
                    },
                    is_vertex: false,
                },
            ));
        }
    }

    best_vertex
        .map(|(_, s)| s)
        .or_else(|| best_edge.map(|(_, s)| s))
}

/// Updates all connectors whose `start_binding` or `end_binding` references any ID in `moved_ids`.
pub fn update_bound_connectors(doc: &mut CanvasDoc, moved_ids: &[u64]) {
    if moved_ids.is_empty() {
        return;
    }
    // Snapshot resolved positions first so we don't borrow `doc.elements` mutably and immutably.
    let mut updates: Vec<(usize, Option<Vec2>, Option<Vec2>)> = Vec::new();
    for (idx, el) in doc.elements.iter().enumerate() {
        if let ElementKind::Connector {
            start_binding,
            end_binding,
            ..
        } = &el.kind
        {
            let new_start = start_binding.and_then(|b| {
                moved_ids
                    .contains(&b.element_id)
                    .then(|| {
                        doc.get(b.element_id)
                            .and_then(|t| resolve_anchor(t, b.anchor))
                    })
                    .flatten()
            });
            let new_end = end_binding.and_then(|b| {
                moved_ids
                    .contains(&b.element_id)
                    .then(|| {
                        doc.get(b.element_id)
                            .and_then(|t| resolve_anchor(t, b.anchor))
                    })
                    .flatten()
            });
            if new_start.is_some() || new_end.is_some() {
                updates.push((idx, new_start, new_end));
            }
        }
    }
    for (idx, new_start, new_end) in updates {
        if let Some(el) = doc.elements.get_mut(idx)
            && let ElementKind::Connector { start, end, .. } = &mut el.kind
        {
            if let Some(s) = new_start {
                *start = s;
            }
            if let Some(e) = new_end {
                *end = e;
            }
        }
    }
}

/// Detaches any connector bindings that refer to elements in `deleted_ids`, keeping connector coordinates.
pub fn detach_bindings_for_deleted(doc: &mut CanvasDoc, deleted_ids: &[u64]) {
    if deleted_ids.is_empty() {
        return;
    }
    for el in &mut doc.elements {
        if let ElementKind::Connector {
            start_binding,
            end_binding,
            ..
        } = &mut el.kind
        {
            if start_binding.is_some_and(|b| deleted_ids.contains(&b.element_id)) {
                *start_binding = None;
            }
            if end_binding.is_some_and(|b| deleted_ids.contains(&b.element_id)) {
                *end_binding = None;
            }
        }
    }
}

// ============================================================================
// Grouping, Cloning/Pasting, Alignment, Distribution & Smart Alignment Guides
// ============================================================================

/// Expands `ids` to include every sibling sharing a `group_id` with any selected element.
pub fn expand_selection_with_groups(doc: &CanvasDoc, ids: &[u64]) -> Vec<u64> {
    let mut group_ids: Vec<u64> = Vec::new();
    for &id in ids {
        if let Some(gid) = doc.get(id).and_then(|e| e.group_id)
            && !group_ids.contains(&gid)
        {
            group_ids.push(gid);
        }
    }
    if group_ids.is_empty() {
        return ids.to_vec();
    }
    let mut out = ids.to_vec();
    for el in &doc.elements {
        if let Some(gid) = el.group_id
            && group_ids.contains(&gid)
            && !out.contains(&el.id)
        {
            out.push(el.id);
        }
    }
    out
}

/// Assigns a fresh shared `group_id` to all elements in `ids` (requires at least 2 existing elements).
pub fn group_elements(doc: &mut CanvasDoc, ids: &[u64]) -> Option<u64> {
    let valid: Vec<u64> = ids
        .iter()
        .copied()
        .filter(|id| doc.get(*id).is_some())
        .collect();
    if valid.len() < 2 {
        return None;
    }
    let gid = doc.next_group_id();
    for el in &mut doc.elements {
        if valid.contains(&el.id) {
            el.group_id = Some(gid);
        }
    }
    Some(gid)
}

/// Clears `group_id` from all elements in `ids` (and any other members of those groups).
pub fn ungroup_elements(doc: &mut CanvasDoc, ids: &[u64]) -> bool {
    let mut gids: Vec<u64> = Vec::new();
    for &id in ids {
        if let Some(gid) = doc.get(id).and_then(|e| e.group_id)
            && !gids.contains(&gid)
        {
            gids.push(gid);
        }
    }
    if gids.is_empty() {
        return false;
    }
    let mut changed = false;
    for el in &mut doc.elements {
        if el.group_id.is_some_and(|g| gids.contains(&g)) {
            el.group_id = None;
            changed = true;
        }
    }
    changed
}

/// Clones `source` elements into `doc` shifted by `offset`, remapping element IDs, internal
/// connector bindings, and group IDs so cloned diagrams keep their structure intact.
pub fn paste_elements(doc: &mut CanvasDoc, source: &[CanvasElement], offset: Vec2) -> Vec<u64> {
    if source.is_empty() {
        return Vec::new();
    }
    let mut id_map: HashMap<u64, u64> = HashMap::with_capacity(source.len());
    let mut group_map: HashMap<u64, u64> = HashMap::new();
    let mut next_id = doc.next_id();
    let mut next_gid = doc.next_group_id();

    for el in source {
        id_map.insert(el.id, next_id);
        next_id = next_id.saturating_add(1);
        if let Some(gid) = el.group_id {
            group_map.entry(gid).or_insert_with(|| {
                let assigned = next_gid;
                next_gid = next_gid.saturating_add(1);
                assigned
            });
        }
    }

    let mut inserted = Vec::with_capacity(source.len());
    for orig in source {
        let new_id = id_map[&orig.id];
        let mut cloned = orig.clone();
        cloned.id = new_id;
        cloned.group_id = orig.group_id.and_then(|g| group_map.get(&g).copied());
        translate_element(&mut cloned, offset.x, offset.y);
        if let ElementKind::Connector {
            start_binding,
            end_binding,
            ..
        } = &mut cloned.kind
        {
            *start_binding = start_binding.and_then(|b| {
                id_map.get(&b.element_id).map(|&mapped| ConnectorBinding {
                    element_id: mapped,
                    anchor: b.anchor,
                })
            });
            *end_binding = end_binding.and_then(|b| {
                id_map.get(&b.element_id).map(|&mapped| ConnectorBinding {
                    element_id: mapped,
                    anchor: b.anchor,
                })
            });
        }
        doc.elements.push(cloned);
        inserted.push(new_id);
    }
    inserted
}

/// Duplicates the elements matching `ids` (preserving document z-order) shifted by `offset`.
pub fn duplicate_elements(doc: &mut CanvasDoc, ids: &[u64], offset: Vec2) -> Vec<u64> {
    let source: Vec<CanvasElement> = doc
        .elements
        .iter()
        .filter(|e| ids.contains(&e.id))
        .cloned()
        .collect();
    paste_elements(doc, &source, offset)
}

/// Alignment operation applied across 2 or more selected elements.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlignOp {
    Left,
    CenterH,
    Right,
    Top,
    CenterV,
    Bottom,
}

/// Aligns all elements in `ids` to their combined bounding box edge or center, updating any bound
/// connectors automatically. Returns `true` if any element moved.
pub fn align_elements(doc: &mut CanvasDoc, ids: &[u64], op: AlignOp) -> bool {
    let rects: Vec<(u64, RectF)> = doc
        .elements
        .iter()
        .filter(|e| ids.contains(&e.id))
        .map(|e| (e.id, element_bounds(e)))
        .collect();
    if rects.len() < 2 {
        return false;
    }
    let mut union = rects[0].1;
    for &(_, r) in &rects[1..] {
        union = union.union(r);
    }
    let mut moved_ids = Vec::new();
    for (id, r) in rects {
        let (dx, dy) = match op {
            AlignOp::Left => (union.left() - r.left(), 0.0),
            AlignOp::CenterH => (union.center().x - r.center().x, 0.0),
            AlignOp::Right => (union.right() - r.right(), 0.0),
            AlignOp::Top => (0.0, union.top() - r.top()),
            AlignOp::CenterV => (0.0, union.center().y - r.center().y),
            AlignOp::Bottom => (0.0, union.bottom() - r.bottom()),
        };
        if (dx.abs() > 1e-3 || dy.abs() > 1e-3)
            && let Some(el) = doc.get_mut(id)
        {
            translate_element(el, dx, dy);
            moved_ids.push(id);
        }
    }
    if moved_ids.is_empty() {
        return false;
    }
    update_bound_connectors(doc, &moved_ids);
    true
}

/// Equal-gap distribution axis applied across 3 or more selected elements.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DistributeOp {
    Horizontal,
    Vertical,
}

/// Distributes 3 or more selected elements with equal gaps between their outer bounding boxes,
/// updating bound connectors automatically. Returns `true` if any element moved.
pub fn distribute_elements(doc: &mut CanvasDoc, ids: &[u64], op: DistributeOp) -> bool {
    let mut items: Vec<(u64, RectF)> = doc
        .elements
        .iter()
        .filter(|e| ids.contains(&e.id))
        .map(|e| (e.id, element_bounds(e)))
        .collect();
    if items.len() < 3 {
        return false;
    }
    match op {
        DistributeOp::Horizontal => {
            items.sort_by(|a, b| a.1.left().total_cmp(&b.1.left()));
            let first_left = items.first().map_or(0.0, |i| i.1.left());
            let last_right = items.last().map_or(0.0, |i| i.1.right());
            let total_w: f32 = items.iter().map(|i| i.1.w).sum();
            let gap = ((last_right - first_left) - total_w) / ((items.len() - 1) as f32);
            let mut cursor = first_left;
            let mut moved_ids = Vec::new();
            for (id, r) in items {
                let dx = cursor - r.left();
                cursor += r.w + gap;
                if dx.abs() > 1e-3
                    && let Some(el) = doc.get_mut(id)
                {
                    translate_element(el, dx, 0.0);
                    moved_ids.push(id);
                }
            }
            if moved_ids.is_empty() {
                return false;
            }
            update_bound_connectors(doc, &moved_ids);
            true
        }
        DistributeOp::Vertical => {
            items.sort_by(|a, b| a.1.top().total_cmp(&b.1.top()));
            let first_top = items.first().map_or(0.0, |i| i.1.top());
            let last_bottom = items.last().map_or(0.0, |i| i.1.bottom());
            let total_h: f32 = items.iter().map(|i| i.1.h).sum();
            let gap = ((last_bottom - first_top) - total_h) / ((items.len() - 1) as f32);
            let mut cursor = first_top;
            let mut moved_ids = Vec::new();
            for (id, r) in items {
                let dy = cursor - r.top();
                cursor += r.h + gap;
                if dy.abs() > 1e-3
                    && let Some(el) = doc.get_mut(id)
                {
                    translate_element(el, 0.0, dy);
                    moved_ids.push(id);
                }
            }
            if moved_ids.is_empty() {
                return false;
            }
            update_bound_connectors(doc, &moved_ids);
            true
        }
    }
}

/// One visual alignment guide line segment in world coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SmartGuideLine {
    pub start: Vec2,
    pub end: Vec2,
}

/// Snap delta and guide segments produced by [`compute_smart_guides`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SmartGuideSnap {
    /// Whether X was snapped by a vertical alignment guide.
    pub snapped_x: bool,
    /// Whether Y was snapped by a horizontal alignment guide.
    pub snapped_y: bool,
    /// Delta to add to the moving selection bounds to lock onto the best guides.
    pub delta: Vec2,
    /// World-space alignment guide lines to draw on the canvas.
    pub guides: Vec<SmartGuideLine>,
}

/// Computes smart alignment snaps and visual guide lines between `moving_rect` and all other
/// non-excluded elements in `doc` within `threshold` world pixels.
pub fn compute_smart_guides(
    doc: &CanvasDoc,
    moving_rect: RectF,
    exclude_ids: &[u64],
    threshold: f32,
) -> SmartGuideSnap {
    let m = moving_rect.normalized();
    let m_xs = [m.left(), m.center().x, m.right()];
    let m_ys = [m.top(), m.center().y, m.bottom()];

    let mut best_dx: Option<(f32, f32, RectF)> = None;
    let mut best_dy: Option<(f32, f32, RectF)> = None;

    for el in &doc.elements {
        if exclude_ids.contains(&el.id) {
            continue;
        }
        let r = element_bounds(el).normalized();
        let t_xs = [r.left(), r.center().x, r.right()];
        let t_ys = [r.top(), r.center().y, r.bottom()];

        for &mx in &m_xs {
            for &tx in &t_xs {
                let d = tx - mx;
                let ad = d.abs();
                if ad <= threshold && best_dx.is_none_or(|(bd, _, _)| ad < bd) {
                    best_dx = Some((ad, d, r));
                }
            }
        }
        for &my in &m_ys {
            for &ty in &t_ys {
                let d = ty - my;
                let ad = d.abs();
                if ad <= threshold && best_dy.is_none_or(|(bd, _, _)| ad < bd) {
                    best_dy = Some((ad, d, r));
                }
            }
        }
    }

    let mut out = SmartGuideSnap::default();
    if let Some((_, dx, _)) = best_dx {
        out.snapped_x = true;
        out.delta.x = dx;
    }
    if let Some((_, dy, _)) = best_dy {
        out.snapped_y = true;
        out.delta.y = dy;
    }

    let final_m = RectF::new(m.x + out.delta.x, m.y + out.delta.y, m.w, m.h);
    let guide_pad = 12.0_f32;
    if let Some((_, _, tr)) = best_dx {
        let fm_xs = [final_m.left(), final_m.center().x, final_m.right()];
        let tr_xs = [tr.left(), tr.center().x, tr.right()];
        if let Some(guide_x) = fm_xs
            .iter()
            .copied()
            .find(|&fx| tr_xs.iter().any(|&tx| (fx - tx).abs() < 0.5))
        {
            let y0 = final_m.top().min(tr.top()) - guide_pad;
            let y1 = final_m.bottom().max(tr.bottom()) + guide_pad;
            out.guides.push(SmartGuideLine {
                start: Vec2::new(guide_x, y0),
                end: Vec2::new(guide_x, y1),
            });
        }
    }
    if let Some((_, _, tr)) = best_dy {
        let fm_ys = [final_m.top(), final_m.center().y, final_m.bottom()];
        let tr_ys = [tr.top(), tr.center().y, tr.bottom()];
        if let Some(guide_y) = fm_ys
            .iter()
            .copied()
            .find(|&fy| tr_ys.iter().any(|&ty| (fy - ty).abs() < 0.5))
        {
            let x0 = final_m.left().min(tr.left()) - guide_pad;
            let x1 = final_m.right().max(tr.right()) + guide_pad;
            out.guides.push(SmartGuideLine {
                start: Vec2::new(x0, guide_y),
                end: Vec2::new(x1, guide_y),
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::{CanvasColor, ElementStyle, StrokeStyle, StrokeWidth};

    fn make_rect(id: u64, x: f32, y: f32, w: f32, h: f32, fill: FillStyle) -> CanvasElement {
        CanvasElement::new(
            id,
            ElementKind::Rect {
                origin: Vec2::new(x, y),
                size: Vec2::new(w, h),
                radius: CornerRadius::Medium,
            },
            ElementStyle {
                fill,
                ..ElementStyle::default()
            },
        )
    }

    #[test]
    fn hit_testing_respects_z_order_for_both_filled_and_unfilled_shapes() {
        let mut doc = CanvasDoc::default();
        let bottom = make_rect(1, 0.0, 0.0, 100.0, 100.0, FillStyle::Tint);
        let top_unfilled = make_rect(2, 20.0, 20.0, 60.0, 60.0, FillStyle::None);
        doc.elements = vec![bottom, top_unfilled];

        // Interior of unfilled top rect hits top rect just like a filled shape
        assert_eq!(hit_test(&doc, Vec2::new(50.0, 50.0), 4.0), Some(2));
        // Border of top unfilled rect hits top rect first
        assert_eq!(hit_test(&doc, Vec2::new(20.0, 50.0), 4.0), Some(2));
        // Area of bottom rect outside top rect still hits bottom rect
        assert_eq!(hit_test(&doc, Vec2::new(10.0, 10.0), 4.0), Some(1));
        // Outside both
        assert_eq!(hit_test(&doc, Vec2::new(200.0, 200.0), 4.0), None);
    }

    #[test]
    fn hit_testing_covers_ellipse_diamond_connector_freehand_and_text() {
        let ellipse = CanvasElement::new(
            1,
            ElementKind::Ellipse {
                origin: Vec2::new(0.0, 0.0),
                size: Vec2::new(100.0, 60.0),
            },
            ElementStyle {
                fill: FillStyle::None,
                ..ElementStyle::default()
            },
        );
        assert!(hit_test_element(&ellipse, Vec2::new(100.0, 30.0), 4.0));
        assert!(hit_test_element(&ellipse, Vec2::new(50.0, 30.0), 4.0));
        assert!(!hit_test_element(&ellipse, Vec2::new(2.0, 2.0), 2.0));

        let diamond = CanvasElement::new(
            2,
            ElementKind::Diamond {
                origin: Vec2::new(0.0, 0.0),
                size: Vec2::new(100.0, 100.0),
            },
            ElementStyle {
                fill: FillStyle::None,
                ..ElementStyle::default()
            },
        );
        assert!(hit_test_element(&diamond, Vec2::new(50.0, 50.0), 2.0));
        // Corner of bounding box is outside diamond
        assert!(!hit_test_element(&diamond, Vec2::new(5.0, 5.0), 2.0));

        let conn = CanvasElement::new(
            3,
            ElementKind::Connector {
                start: Vec2::new(0.0, 0.0),
                end: Vec2::new(100.0, 100.0),
                start_head: ArrowHead::None,
                end_head: ArrowHead::SolidTriangle,
                start_binding: None,
                end_binding: None,
            },
            ElementStyle::default(),
        );
        assert!(hit_test_element(&conn, Vec2::new(50.0, 51.0), 4.0));
        assert!(!hit_test_element(&conn, Vec2::new(10.0, 90.0), 4.0));

        let freehand = CanvasElement::new(
            4,
            ElementKind::Freehand {
                points: vec![
                    Vec2::new(0.0, 0.0),
                    Vec2::new(40.0, 0.0),
                    Vec2::new(40.0, 40.0),
                ],
            },
            ElementStyle::default(),
        );
        assert!(hit_test_element(&freehand, Vec2::new(20.0, 1.0), 4.0));
        assert!(!hit_test_element(&freehand, Vec2::new(10.0, 30.0), 4.0));

        let text = CanvasElement::new(
            5,
            ElementKind::Text {
                origin: Vec2::new(10.0, 20.0),
                content: "Hello 世界".into(),
                font_size: 16.0,
                align: TextAlign::Left,
            },
            ElementStyle::default(),
        );
        assert!(hit_test_element(&text, Vec2::new(25.0, 28.0), 2.0));
        assert!(!hit_test_element(&text, Vec2::new(25.0, 80.0), 2.0));
    }

    #[test]
    fn marquee_selection_selects_intersecting_elements() {
        let mut doc = CanvasDoc::default();
        doc.elements
            .push(make_rect(1, 0.0, 0.0, 40.0, 40.0, FillStyle::Tint));
        doc.elements
            .push(make_rect(2, 100.0, 100.0, 40.0, 40.0, FillStyle::Tint));
        doc.elements.push(CanvasElement::new(
            3,
            ElementKind::Connector {
                start: Vec2::new(0.0, 100.0),
                end: Vec2::new(100.0, 0.0),
                start_head: ArrowHead::None,
                end_head: ArrowHead::OpenV,
                start_binding: None,
                end_binding: None,
            },
            ElementStyle::default(),
        ));

        // Small marquee near (5, 5) hits rect 1, misses diagonal connector 3 even though inside its AABB
        let ids = elements_in_rect(&doc, RectF::new(0.0, 0.0, 10.0, 10.0));
        assert_eq!(ids, vec![1]);

        // Marquee crossing center hits connector 3
        let ids = elements_in_rect(&doc, RectF::new(45.0, 45.0, 10.0, 10.0));
        assert_eq!(ids, vec![3]);
    }

    #[test]
    fn resize_handles_support_normal_and_flipped_drags_without_nan() {
        let mut rect = make_rect(1, 10.0, 20.0, 50.0, 40.0, FillStyle::Tint);
        let bounds = element_bounds(&rect);
        assert_eq!(
            hit_test_handle(bounds, Vec2::new(60.0, 60.0), 6.0),
            Some(ResizeHandle::Se)
        );
        // Flip SE across NW: right moves from 60 -> -20, bottom from 60 -> -10
        resize_element(&mut rect, ResizeHandle::Se, Vec2::new(-80.0, -70.0));
        let b = element_bounds(&rect);
        assert!(b.x.is_finite() && b.y.is_finite() && b.w >= 1.0 && b.h >= 1.0);
        assert!((b.x - (-20.0)).abs() < 1e-3);
        assert!((b.w - 30.0).abs() < 1e-3);
        assert!((b.y - (-10.0)).abs() < 1e-3);
        assert!((b.h - 30.0).abs() < 1e-3);

        // Collapse to zero: clamped cleanly to MIN_SHAPE_SIZE
        let mut rect2 = make_rect(2, 0.0, 0.0, 50.0, 50.0, FillStyle::Tint);
        resize_element(&mut rect2, ResizeHandle::E, Vec2::new(-50.0, 0.0));
        let b2 = element_bounds(&rect2);
        assert!(b2.w >= MIN_SHAPE_SIZE && b2.w.is_finite());

        // Freehand vertical line (zero width) resizes cleanly without NaN
        let mut line = CanvasElement::new(
            3,
            ElementKind::Freehand {
                points: vec![Vec2::new(10.0, 0.0), Vec2::new(10.0, 40.0)],
            },
            ElementStyle::default(),
        );
        resize_element(&mut line, ResizeHandle::Se, Vec2::new(20.0, 40.0));
        if let ElementKind::Freehand { points } = &line.kind {
            assert!(points.iter().all(|p| p.is_finite()));
        }
    }

    #[test]
    fn douglas_peucker_simplifies_collinear_points_and_keeps_corners() {
        let pts = vec![
            Vec2::new(0.0, 0.0),
            Vec2::new(10.0, 0.1),
            Vec2::new(20.0, -0.1),
            Vec2::new(30.0, 0.0),
            Vec2::new(30.0, 30.0),
        ];
        let simplified = simplify_freehand(&pts, 1.0);
        assert_eq!(
            simplified,
            vec![
                Vec2::new(0.0, 0.0),
                Vec2::new(30.0, 0.0),
                Vec2::new(30.0, 30.0)
            ]
        );
        let curves = smooth_freehand_curves(&simplified);
        assert_eq!(curves.len(), 1);
        assert_eq!(curves[0], (simplified[0], simplified[1], simplified[2]));
    }

    #[test]
    fn dash_splitting_produces_expected_segments() {
        let poly = vec![Vec2::new(0.0, 0.0), Vec2::new(25.0, 0.0)];
        let dashes = split_dashed_polyline(&poly, 6.0, 4.5);
        // [0..6], [10.5..16.5], [21..25] => 3 dashes
        assert_eq!(dashes.len(), 3);
        assert!((dashes[0][0].x - 0.0).abs() < 1e-3);
        assert!((dashes[0][1].x - 6.0).abs() < 1e-3);
        assert!((dashes[1][0].x - 10.5).abs() < 1e-3);
        assert!((dashes[1][1].x - 16.5).abs() < 1e-3);
        assert!((dashes[2][0].x - 21.0).abs() < 1e-3);
        assert!((dashes[2][1].x - 25.0).abs() < 1e-3);
    }

    #[test]
    fn sketch_geometry_and_fills_are_deterministic_and_clipped() {
        let rect = make_rect(42, 10.0, 20.0, 120.0, 80.0, FillStyle::Hatch);
        let a = sketch_rect(
            Vec2::new(10.0, 20.0),
            Vec2::new(120.0, 80.0),
            CornerRadius::Medium,
            42,
        );
        let b = sketch_rect(
            Vec2::new(10.0, 20.0),
            Vec2::new(120.0, 80.0),
            CornerRadius::Medium,
            42,
        );
        assert_eq!(a, b);
        assert!(!a.is_empty());

        let fa = generate_fill_geometry(&rect, StrokeFeel::Sketch);
        let fb = generate_fill_geometry(&rect, StrokeFeel::Sketch);
        assert_eq!(fa, fb);
        assert!(!fa.strokes.is_empty());

        // Check every textured fill produces non-empty deterministic geometry inside ellipse too
        for fill in [
            FillStyle::Hatch,
            FillStyle::CrossHatch,
            FillStyle::Dots,
            FillStyle::Zigzag,
            FillStyle::Marker,
        ] {
            let el = CanvasElement::new(
                77,
                ElementKind::Ellipse {
                    origin: Vec2::new(0.0, 0.0),
                    size: Vec2::new(120.0, 80.0),
                },
                ElementStyle {
                    stroke: CanvasColor::Blue,
                    fill,
                    stroke_width: StrokeWidth::Medium,
                    stroke_style: StrokeStyle::Solid,
                    opacity: 1.0,
                },
            );
            let g1 = generate_fill_geometry(&el, StrokeFeel::Sketch);
            let g2 = generate_fill_geometry(&el, StrokeFeel::Sketch);
            assert_eq!(g1, g2);
            assert!(
                !g1.strokes.is_empty() || !g1.dots.is_empty(),
                "expected fill geometry for {fill:?}"
            );
        }
    }

    #[test]
    fn z_order_and_translate_helpers_work() {
        let mut doc = CanvasDoc {
            elements: vec![
                make_rect(1, 0.0, 0.0, 10.0, 10.0, FillStyle::Tint),
                make_rect(2, 0.0, 0.0, 10.0, 10.0, FillStyle::Tint),
                make_rect(3, 0.0, 0.0, 10.0, 10.0, FillStyle::Tint),
            ],
            ..CanvasDoc::default()
        };
        assert!(bring_to_front(&mut doc, 1));
        assert_eq!(
            doc.elements.iter().map(|e| e.id).collect::<Vec<_>>(),
            [2, 3, 1]
        );
        assert!(!bring_to_front(&mut doc, 1));
        assert!(send_to_back(&mut doc, 1));
        assert_eq!(
            doc.elements.iter().map(|e| e.id).collect::<Vec<_>>(),
            [1, 2, 3]
        );
        assert!(move_forward(&mut doc, 1));
        assert_eq!(
            doc.elements.iter().map(|e| e.id).collect::<Vec<_>>(),
            [2, 1, 3]
        );
        assert!(move_backward(&mut doc, 3));
        assert_eq!(
            doc.elements.iter().map(|e| e.id).collect::<Vec<_>>(),
            [2, 3, 1]
        );

        translate_element(&mut doc.elements[0], 15.0, -5.0);
        let b = element_bounds(&doc.elements[0]);
        assert_eq!((b.x, b.y), (15.0, -5.0));
    }

    #[test]
    fn grid_snapping_rounds_points_and_rects_to_step() {
        assert_eq!(snap_scalar(29.0, GRID_STEP), 20.0);
        assert_eq!(snap_scalar(31.0, GRID_STEP), 40.0);
        assert_eq!(snap_scalar(-11.0, GRID_STEP), -20.0);
        assert_eq!(
            snap_point(Vec2::new(12.0, 48.0), GRID_STEP),
            Vec2::new(20.0, 40.0)
        );
        let r = snap_rect(RectF::new(12.0, 27.0, 3.0, 52.0), GRID_STEP, GRID_STEP);
        assert_eq!(r, RectF::new(20.0, 20.0, 20.0, 60.0));
    }

    #[test]
    fn connector_snaps_to_shape_vertices_and_edges_and_follows_transforms() {
        let mut doc = CanvasDoc::default();
        let rect_id = doc.push(
            ElementKind::Rect {
                origin: Vec2::new(100.0, 100.0),
                size: Vec2::new(120.0, 80.0),
                radius: CornerRadius::Medium,
            },
            ElementStyle::default(),
        );
        let diamond_id = doc.push(
            ElementKind::Diamond {
                origin: Vec2::new(300.0, 100.0),
                size: Vec2::new(100.0, 80.0),
            },
            ElementStyle::default(),
        );
        let ellipse_id = doc.push(
            ElementKind::Ellipse {
                origin: Vec2::new(100.0, 260.0),
                size: Vec2::new(120.0, 60.0),
            },
            ElementStyle::default(),
        );

        // Near rect top-right corner (220, 100) -> snaps to exact vertex
        let snap_v = snap_connector_to_shapes(&doc, Vec2::new(224.0, 103.0), None, 14.0, 12.0)
            .expect("should snap to rect corner");
        assert!(snap_v.is_vertex);
        assert_eq!(snap_v.binding.element_id, rect_id);
        assert!((snap_v.point.x - 220.0).abs() < 1e-3);
        assert!((snap_v.point.y - 100.0).abs() < 1e-3);

        // Near rect right edge off-midpoint (220, 120) -> snaps to edge
        let snap_e = snap_connector_to_shapes(&doc, Vec2::new(225.0, 120.0), None, 10.0, 12.0)
            .expect("should snap to rect right edge");
        assert!(!snap_e.is_vertex);
        assert_eq!(snap_e.binding.element_id, rect_id);
        assert!((snap_e.point.x - 220.0).abs() < 1e-3);
        assert!((snap_e.point.y - 120.0).abs() < 1e-3);

        // Near diamond left vertex (300, 140) -> snaps to vertex
        let snap_d = snap_connector_to_shapes(&doc, Vec2::new(295.0, 142.0), None, 14.0, 12.0)
            .expect("should snap to diamond left vertex");
        assert!(snap_d.is_vertex);
        assert_eq!(snap_d.binding.element_id, diamond_id);
        assert!((snap_d.point.x - 300.0).abs() < 1e-3);
        assert!((snap_d.point.y - 140.0).abs() < 1e-3);

        // Near ellipse top point (160, 260) -> snaps to cardinal anchor
        let snap_el = snap_connector_to_shapes(&doc, Vec2::new(162.0, 256.0), None, 14.0, 12.0)
            .expect("should snap to ellipse top anchor");
        assert!(snap_el.is_vertex);
        assert_eq!(snap_el.binding.element_id, ellipse_id);
        assert!((snap_el.point.x - 160.0).abs() < 1e-3);
        assert!((snap_el.point.y - 260.0).abs() < 1e-3);

        // Add bound connector from rect right edge to diamond left vertex
        let conn_id = doc.push(
            ElementKind::Connector {
                start: snap_e.point,
                end: snap_d.point,
                start_head: ArrowHead::None,
                end_head: ArrowHead::OpenV,
                start_binding: Some(snap_e.binding),
                end_binding: Some(snap_d.binding),
            },
            ElementStyle::default(),
        );

        // Translate rect by (+40, +20) and resize diamond: connector follows both
        if let Some(el) = doc.get_mut(rect_id) {
            translate_element(el, 40.0, 20.0);
        }
        update_bound_connectors(&mut doc, &[rect_id]);
        if let ElementKind::Connector { start, end, .. } = &doc.get(conn_id).unwrap().kind {
            assert!((start.x - 260.0).abs() < 1e-3);
            assert!((start.y - 140.0).abs() < 1e-3);
            assert!((end.x - 300.0).abs() < 1e-3);
            assert!((end.y - 140.0).abs() < 1e-3);
        } else {
            panic!("expected connector");
        }

        // Delete diamond -> end_binding detached cleanly while preserving coordinates
        doc.remove(diamond_id);
        detach_bindings_for_deleted(&mut doc, &[diamond_id]);
        if let ElementKind::Connector {
            start_binding,
            end_binding,
            ..
        } = &doc.get(conn_id).unwrap().kind
        {
            assert!(start_binding.is_some());
            assert!(end_binding.is_none());
        } else {
            panic!("expected connector");
        }
    }

    #[test]
    fn group_duplicate_align_distribute_and_smart_guides_work() {
        let mut doc = CanvasDoc::default();
        let a = doc.push(
            ElementKind::Rect {
                origin: Vec2::new(0.0, 0.0),
                size: Vec2::new(40.0, 40.0),
                radius: CornerRadius::Medium,
            },
            ElementStyle::default(),
        );
        let b = doc.push(
            ElementKind::Rect {
                origin: Vec2::new(100.0, 60.0),
                size: Vec2::new(40.0, 40.0),
                radius: CornerRadius::Medium,
            },
            ElementStyle::default(),
        );
        let c = doc.push(
            ElementKind::Rect {
                origin: Vec2::new(280.0, 120.0),
                size: Vec2::new(40.0, 40.0),
                radius: CornerRadius::Medium,
            },
            ElementStyle::default(),
        );
        let conn = doc.push(
            ElementKind::Connector {
                start: Vec2::new(40.0, 20.0),
                end: Vec2::new(100.0, 80.0),
                start_head: ArrowHead::None,
                end_head: ArrowHead::OpenV,
                start_binding: Some(ConnectorBinding {
                    element_id: a,
                    anchor: ShapeAnchor::Point { index: 5 },
                }),
                end_binding: Some(ConnectorBinding {
                    element_id: b,
                    anchor: ShapeAnchor::Point { index: 7 },
                }),
            },
            ElementStyle::default(),
        );

        // Grouping expands selection and ungroups cleanly.
        let gid = group_elements(&mut doc, &[a, b]).expect("group created");
        assert_eq!(expand_selection_with_groups(&doc, &[a]), vec![a, b]);
        assert_eq!(doc.get(a).unwrap().group_id, Some(gid));

        // Duplicate remaps IDs, internal connector bindings, and group IDs.
        let dup_ids = duplicate_elements(&mut doc, &[a, b, conn], Vec2::new(20.0, 20.0));
        assert_eq!(dup_ids.len(), 3);
        let dup_a = dup_ids[0];
        let dup_b = dup_ids[1];
        let dup_conn = dup_ids[2];
        assert_ne!(doc.get(dup_a).unwrap().group_id, Some(gid));
        assert_eq!(
            doc.get(dup_a).unwrap().group_id,
            doc.get(dup_b).unwrap().group_id
        );
        if let ElementKind::Connector {
            start_binding,
            end_binding,
            ..
        } = &doc.get(dup_conn).unwrap().kind
        {
            assert_eq!(start_binding.unwrap().element_id, dup_a);
            assert_eq!(end_binding.unwrap().element_id, dup_b);
        } else {
            panic!("expected duplicated connector");
        }

        assert!(ungroup_elements(&mut doc, &[a]));
        assert_eq!(doc.get(a).unwrap().group_id, None);
        assert_eq!(doc.get(b).unwrap().group_id, None);

        // Align Left moves b and c to x = 0.0 and updates bound connector endpoint.
        assert!(align_elements(&mut doc, &[a, b, c], AlignOp::Top));
        assert!((element_bounds(doc.get(b).unwrap()).top() - 0.0).abs() < 1e-3);
        assert!((element_bounds(doc.get(c).unwrap()).top() - 0.0).abs() < 1e-3);

        // Distribute Horizontal places b centered between a (x=0..40) and c (x=280..320) -> b.x = 140
        assert!(distribute_elements(
            &mut doc,
            &[a, b, c],
            DistributeOp::Horizontal
        ));
        assert!((element_bounds(doc.get(b).unwrap()).left() - 140.0).abs() < 1e-3);

        // Smart guides snap near a's center X (20.0) when moving a shape at x = 3..43 (center 23.0).
        let snap = compute_smart_guides(
            &doc,
            RectF::new(3.0, 200.0, 40.0, 40.0),
            &[b, c, dup_a, dup_b, dup_conn, conn],
            6.0,
        );
        assert!(snap.snapped_x);
        assert!((snap.delta.x - (-3.0)).abs() < 1e-3);
        assert!(!snap.guides.is_empty());
    }

    #[test]
    fn sketch_passes_distinguish_primary_secondary_and_dashed_uses_primary_only() {
        let solid_rect = CanvasElement::new(
            10,
            ElementKind::Rect {
                origin: Vec2::new(0.0, 0.0),
                size: Vec2::new(120.0, 80.0),
                radius: CornerRadius::Medium,
            },
            ElementStyle::default(),
        );
        let passes = element_stroke_passes(&solid_rect, StrokeFeel::Sketch);
        assert_eq!(passes.len(), 2);
        assert!(passes[0].is_primary());
        assert!(!passes[1].is_primary());
        assert!(passes[1].width_scale < passes[0].width_scale);
        assert!(passes[1].opacity_scale < passes[0].opacity_scale);

        let mut dashed_rect = solid_rect.clone();
        dashed_rect.style.stroke_style = StrokeStyle::Dashed;
        let dashed_passes = element_stroke_passes(&dashed_rect, StrokeFeel::Sketch);
        assert!(!dashed_passes.is_empty());
        assert!(dashed_passes.iter().all(StrokePass::is_primary));

        // Organic fill polygon is produced only in Sketch mode for fillable shapes.
        assert!(element_fill_polygon(&solid_rect, StrokeFeel::Crisp).is_none());
        let fill_poly = element_fill_polygon(&solid_rect, StrokeFeel::Sketch)
            .expect("rounded rect fill polygon in sketch mode");
        assert!(fill_poly.len() >= 16);

        let diamond = CanvasElement::new(
            11,
            ElementKind::Diamond {
                origin: Vec2::new(0.0, 0.0),
                size: Vec2::new(100.0, 100.0),
            },
            ElementStyle::default(),
        );
        assert!(element_fill_polygon(&diamond, StrokeFeel::Sketch).is_some());

        let ellipse = CanvasElement::new(
            12,
            ElementKind::Ellipse {
                origin: Vec2::new(0.0, 0.0),
                size: Vec2::new(100.0, 60.0),
            },
            ElementStyle::default(),
        );
        assert!(element_fill_polygon(&ellipse, StrokeFeel::Sketch).is_some());
    }

    #[test]
    fn marker_closed_rounded_rect_splits_into_non_self_intersecting_chunks_and_crayon_emits_grain()
    {
        let outline =
            rect_outline_polyline(Vec2::ZERO, Vec2::new(160.0, 120.0), CornerRadius::Large);
        let marker = build_brush_geometry(&outline, 3.0, StrokeBrush::Marker, 42);
        assert!(
            marker.polygons.len() >= 2,
            "closed marker loop should split into multiple polygons to avoid self-intersection cutouts"
        );
        assert!(marker.polygons.iter().all(|(p, _)| p.len() >= 4));

        let crayon = build_brush_geometry(&outline, 3.0, StrokeBrush::Crayon, 42);
        assert!(
            crayon.polygons.len() >= 2,
            "crayon emits porous lane-based pigment strips"
        );
        assert!(
            crayon.polygons.iter().any(|(_, op)| *op < 0.99)
                && crayon.polygons.iter().any(|(_, op)| *op > 0.99),
            "crayon emits multi-tier wax opacity layers"
        );
        assert!(
            !crayon.dots.is_empty(),
            "crayon emits clinging solid outer crumbs"
        );

        // Overpainting: different seeds on the same stroke produce different grain patterns.
        let crayon_b = build_brush_geometry(&outline, 3.0, StrokeBrush::Crayon, 99);
        assert_ne!(crayon.polygons, crayon_b.polygons);

        // Live drawing stability: extending a stroke keeps earlier outer crumbs deterministic.
        let short: Vec<Vec2> = (0..12).map(|i| Vec2::new(i as f32 * 4.0, 0.0)).collect();
        let long: Vec<Vec2> = (0..24).map(|i| Vec2::new(i as f32 * 4.0, 0.0)).collect();
        let g_short = build_brush_geometry(&short, 6.0, StrokeBrush::Crayon, 7);
        let g_long = build_brush_geometry(&long, 6.0, StrokeBrush::Crayon, 7);
        let early_short: Vec<_> = g_short
            .dots
            .iter()
            .filter(|(p, _, _)| p.x < 24.0)
            .copied()
            .collect();
        let early_long: Vec<_> = g_long
            .dots
            .iter()
            .filter(|(p, _, _)| p.x < 24.0)
            .copied()
            .collect();
        assert_eq!(early_short, early_long);

        let oil = |seed| build_brush_geometry(&long, 6.0, StrokeBrush::OilPastel, seed);
        let stroke = oil(7);
        assert_eq!(stroke.polygons, oil(7).polygons);
        assert_ne!(stroke.polygons, oil(8).polygons);
        assert!(
            stroke
                .polygons
                .iter()
                .any(|(_, opacity)| (0.52..0.76).contains(opacity))
        );
        assert!(stroke.polygons.iter().all(|(points, _)| points.len() >= 3
            && points.iter().all(|p| p.x.is_finite() && p.y.is_finite())));

        let pastel = build_brush_geometry(&outline, 3.0, StrokeBrush::OilPastel, 42);
        assert!(
            pastel.polygons.len() >= 4,
            "closed oil pastel loop emits halo + core non-self-intersecting chunks"
        );
        assert!(
            pastel.polylines.is_empty(),
            "oil pastel has no internal scribble wires"
        );

        assert_eq!(
            StrokeBrush::from_str_lossy("oil_pastel"),
            StrokeBrush::OilPastel,
        );
        assert_eq!(StrokeBrush::from_str_lossy("crayon"), StrokeBrush::Crayon);
    }
}
