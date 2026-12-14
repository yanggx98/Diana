//! Paint-only entrance animations for newly created blocks in Live mode.
//!
//! Layout always computes the final post-insertion geometry immediately (zero text re-shaping
//! across animation frames). During the short entrance window, downstream lines receive a
//! decaying negative vertical offset (`PaintPass::dy`) while the newly created block is painted
//! in its own clipped pass with style-specific motion and overlays.

use std::{
    rc::Rc,
    time::{Duration, Instant},
};

use gpui::{
    BorderStyle, Bounds, BoxShadow, Corners, Edges, Global, Hsla, Pixels, Window, fill, hsla,
    point, px, quad, size,
};

use super::{
    layout::EditorLayout,
    style::{BlockMetrics, Palette, callout_colors},
};

/// Entrance animation style for newly created blocks in Live mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum BlockAnimStyle {
    Off,
    #[default]
    Clip,
    Spring,
    Wipe,
    Stagger,
    Pulse,
}

impl BlockAnimStyle {
    pub const ALL: &'static [Self] = &[
        Self::Off,
        Self::Clip,
        Self::Spring,
        Self::Wipe,
        Self::Stagger,
        Self::Pulse,
    ];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Clip => "clip",
            Self::Spring => "spring",
            Self::Wipe => "wipe",
            Self::Stagger => "stagger",
            Self::Pulse => "pulse",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|s| s.id() == id)
    }

    pub const fn duration_secs(self) -> f32 {
        match self {
            Self::Off => 0.0,
            Self::Clip => 0.165,
            Self::Spring => 0.240,
            Self::Wipe => 0.210,
            Self::Stagger => 0.250,
            Self::Pulse => 0.260,
        }
    }
}

/// Global preference holding the active [`BlockAnimStyle`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BlockAnim(pub BlockAnimStyle);

impl Global for BlockAnim {}

/// Structural category of a newly created block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SpawnKind {
    /// Card-framed or multi-line block (code, diagram, math, callout, link card, table).
    Container,
    /// Horizontal divider (`---`).
    Rule,
    /// Single-line block structure (heading, blockquote, list item, task item).
    InlineBlock,
    /// Standalone image line(s), which may finish async decoding shortly after insertion.
    Image {
        line_count: usize,
        decoded_seen: bool,
    },
}

/// Active block creation animation state stored inside [`super::EditorAnim`].
#[derive(Clone, Copy, Debug)]
pub(crate) struct BlockSpawn {
    /// Byte offset of the opening line of the spawned block.
    pub start: usize,
    pub kind: SpawnKind,
    /// Total layout height before the insertion edit, if the editor had already been laid out.
    pub prev_total_height: Option<Pixels>,
    /// Height of the line at the insertion site before the edit.
    pub old_line_height: Pixels,
    /// Locked downstream push distance computed on the first laid-out frame.
    pub locked_delta: Option<Pixels>,
    /// Linear progress `0.0..=1.0`.
    pub progress: f32,
    /// `true` before the very first frame has been painted at `progress = 0.0`.
    pub fresh: bool,
    pub style: BlockAnimStyle,
    pub created_at: Instant,
}

impl BlockSpawn {
    pub fn new(
        start: usize,
        kind: SpawnKind,
        prev_total_height: Option<Pixels>,
        old_line_height: Pixels,
        style: BlockAnimStyle,
    ) -> Option<Self> {
        if style == BlockAnimStyle::Off {
            return None;
        }
        Some(Self {
            start,
            kind,
            prev_total_height,
            old_line_height,
            locked_delta: None,
            progress: 0.0,
            fresh: true,
            style,
            created_at: Instant::now(),
        })
    }

    /// Advances the animation for a paint frame. The first frame paints at `0.0`; subsequent
    /// frames advance by `dt` seconds. Returns `true` while still active (`progress < 1.0`).
    pub fn advance_frame(&mut self, dt: f32) -> bool {
        if self.fresh {
            self.fresh = false;
            return self.style.duration_secs() > 0.0;
        }
        self.step(dt)
    }

    /// Steps progress forward by `dt` seconds. Returns `true` while still animating.
    pub fn step(&mut self, dt: f32) -> bool {
        let dur = self.style.duration_secs();
        if dur <= 0.0 {
            self.progress = 1.0;
            return false;
        }
        self.progress = (self.progress + dt / dur).min(1.0);
        self.progress < 1.0
    }
}

#[derive(Clone, Copy, Debug)]
enum ContainerSurface {
    Plain,
    Code,
    Callout(diana_core::callout::CalloutColor),
    Table,
}

/// Per-frame resolved geometry and style curves for an active [`BlockSpawn`].
pub(crate) struct SpawnPreview {
    pub style: BlockAnimStyle,
    pub kind: SpawnKind,
    pub progress: f32,
    pub first: usize,
    pub last: usize,
    /// Full layout vertical span of `first..=last` (including block padding/margins).
    pub span_top: Pixels,
    pub span_bottom: Pixels,
    /// Visual card/box vertical bounds inside `span_top..span_bottom`.
    pub box_top: Pixels,
    pub box_bottom: Pixels,
    pub radius: Pixels,
    pub is_container: bool,
    surface: ContainerSurface,
    pub downstream_dy: Pixels,
    self_dy: Pixels,
    fade_alpha: f32,
    visible_line_indices: Vec<usize>,
}

impl SpawnPreview {
    pub fn resolve(
        spawn: &mut BlockSpawn,
        layout: &EditorLayout,
        metrics: &BlockMetrics,
    ) -> Option<Self> {
        if spawn.style == BlockAnimStyle::Off || layout.lines.is_empty() {
            return None;
        }
        let first = layout.line_for_index(spawn.start)?;
        if layout.lines.get(first)?.start != spawn.start {
            return None;
        }

        // If a pasted/dropped image finishes async decoding right after insertion, restart the
        // entrance from the placeholder height so the picture visibly expands into place.
        if let SpawnKind::Image {
            line_count,
            ref mut decoded_seen,
        } = spawn.kind
        {
            let max_last = (first + line_count.saturating_sub(1)).min(layout.lines.len() - 1);
            let any_decoded = layout.lines[first..=max_last]
                .iter()
                .any(|l| l.image.is_some());
            if any_decoded && !*decoded_seen {
                *decoded_seen = true;
                if spawn.progress > 0.0 && spawn.created_at.elapsed() <= Duration::from_millis(650)
                {
                    spawn.prev_total_height = None;
                    spawn.locked_delta = None;
                    spawn.old_line_height = spawn.old_line_height.max(layout.line_height);
                    spawn.progress = 0.0;
                }
            }
        }

        let (last, box_top, box_bottom, radius, is_container, surface) = if let Some(callout) =
            layout
                .callout_boxes
                .iter()
                .find(|b| b.first == first || b.start == spawn.start)
        {
            (
                callout.last,
                callout.top,
                callout.bottom,
                metrics.callout_radius,
                true,
                ContainerSurface::Callout(callout.color),
            )
        } else if let Some(dbox) = layout
            .diagram_boxes
            .iter()
            .find(|b| b.first == first || b.start == spawn.start)
        {
            let (top, bottom, surf) =
                if let Some(cb) = layout.code_boxes.iter().find(|cb| cb.first == dbox.first) {
                    (
                        dbox.top.min(cb.top),
                        dbox.bottom.max(cb.bottom),
                        ContainerSurface::Code,
                    )
                } else {
                    (dbox.top, dbox.bottom, ContainerSurface::Plain)
                };
            (dbox.last, top, bottom, metrics.code_radius, true, surf)
        } else if let Some(cbox) = layout
            .card_boxes
            .iter()
            .find(|b| b.line == first || b.start == spawn.start)
        {
            let last = layout
                .block_boxes
                .iter()
                .find(|bb| bb.first <= first && first <= bb.last)
                .map_or(first, |bb| bb.last);
            (
                last,
                cbox.rect.origin.y,
                cbox.rect.origin.y + cbox.rect.size.height,
                px(8.0),
                true,
                ContainerSurface::Plain,
            )
        } else if let Some(cb) = layout.code_boxes.iter().find(|b| b.first == first) {
            (
                cb.last,
                cb.top,
                cb.bottom,
                metrics.code_radius,
                true,
                ContainerSurface::Code,
            )
        } else if let Some(tb) = layout.table_boxes.iter().find(|b| b.start == spawn.start) {
            let mut last = first;
            while last + 1 < layout.lines.len() && layout.lines[last + 1].table.is_some() {
                last += 1;
            }
            (
                last,
                tb.top(),
                tb.bottom(),
                px(4.0),
                true,
                ContainerSurface::Table,
            )
        } else if let SpawnKind::Image { line_count, .. } = spawn.kind {
            let limit = (first + line_count.saturating_sub(1)).min(layout.lines.len() - 1);
            let mut last = first;
            while last < limit
                && layout.lines[last + 1]
                    .display
                    .as_ref()
                    .is_some_and(|d| d.block.image.is_some())
            {
                last += 1;
            }
            let (top, bottom) = if first == last
                && let Some(slot) = &layout.lines[first].image
            {
                let t = layout.lines[first].y + layout.lines[first].pad_top;
                (t, t + slot.height)
            } else {
                (
                    layout.lines[first].y + layout.lines[first].pad_top,
                    (layout.lines[last].y + layout.lines[last].height
                        - layout.lines[last].pad_bottom)
                        .max(layout.lines[first].y + px(1.0)),
                )
            };
            (last, top, bottom, px(4.0), true, ContainerSurface::Plain)
        } else if spawn.kind == SpawnKind::Rule {
            let line = &layout.lines[first];
            (
                first,
                line.y,
                line.y + line.height,
                px(2.0),
                false,
                ContainerSurface::Plain,
            )
        } else {
            let line = &layout.lines[first];
            (
                first,
                line.y,
                line.y + line.height,
                px(4.0),
                false,
                ContainerSurface::Plain,
            )
        };

        let span_top = layout.lines[first].y;
        let span_bottom = layout.lines[last].y + layout.lines[last].height;
        let span_h = (span_bottom - span_top).max(Pixels::ZERO);

        let delta = *spawn.locked_delta.get_or_insert_with(|| {
            if let Some(prev_total) = spawn.prev_total_height {
                (layout.total_height - prev_total).max(Pixels::ZERO)
            } else {
                (span_h - spawn.old_line_height).max(Pixels::ZERO)
            }
        });

        let t = spawn.progress.clamp(0.0, 1.0);
        let (downstream_dy, self_dy, fade_alpha) = match spawn.style {
            BlockAnimStyle::Off => (Pixels::ZERO, Pixels::ZERO, 0.0),
            BlockAnimStyle::Clip => {
                let e = ease_out_cubic(t);
                let rise = if is_container { 6.0 } else { 4.5 };
                let fade = if spawn.kind == SpawnKind::Rule {
                    0.65 * (1.0 - e)
                } else {
                    0.86 * (1.0 - e)
                };
                (-delta * (1.0 - e), px(rise * (1.0 - e)), fade)
            }
            BlockAnimStyle::Spring => {
                let e_push = ease_out_cubic((t * 1.25).min(1.0));
                let e_spring = ease_out_back(t);
                let travel = if is_container { 14.0 } else { 7.0 };
                let e_fade = ease_out_cubic((t * 1.65).min(1.0));
                (
                    -delta * (1.0 - e_push),
                    px(travel * (1.0 - e_spring)),
                    (1.0 - e_fade) * 0.88,
                )
            }
            BlockAnimStyle::Wipe => {
                let e_push = ease_out_quart((t * 1.3).min(1.0));
                (-delta * (1.0 - e_push), Pixels::ZERO, 0.0)
            }
            BlockAnimStyle::Stagger => {
                let e_outer = ease_out_quart((t / 0.58).min(1.0));
                (-delta * (1.0 - e_outer), Pixels::ZERO, 0.0)
            }
            BlockAnimStyle::Pulse => {
                let e_snap = ease_out_quart((t / 0.45).min(1.0));
                (-delta * (1.0 - e_snap), px(4.0 * (1.0 - e_snap)), 0.0)
            }
        };

        let visible_line_indices = if spawn.style == BlockAnimStyle::Stagger {
            (first..=last)
                .filter(|&i| {
                    let l = &layout.lines[i];
                    l.height > px(0.5) && !l.table.as_ref().is_some_and(|t| t.delimiter)
                })
                .collect()
        } else {
            Vec::new()
        };

        Some(Self {
            style: spawn.style,
            kind: spawn.kind,
            progress: t,
            first,
            last,
            span_top,
            span_bottom,
            box_top,
            box_bottom,
            radius,
            is_container,
            surface,
            downstream_dy,
            self_dy,
            fade_alpha,
            visible_line_indices,
        })
    }

    fn stagger_row_state(&self, line: usize) -> (Pixels, f32) {
        let count = self.visible_line_indices.len();
        if count == 0 {
            let e = ease_out_cubic(self.progress);
            return (px(6.0 * (1.0 - e)), 0.90 * (1.0 - e));
        }
        let pos = self
            .visible_line_indices
            .iter()
            .position(|&i| i >= line)
            .unwrap_or(count - 1);
        let delay = if count <= 1 {
            0.0
        } else {
            (pos as f32 / count as f32) * 0.42
        };
        let local = ((self.progress - delay) / 0.58).clamp(0.0, 1.0);
        let e = ease_out_cubic(local);
        (px(8.0 * (1.0 - e)), 0.94 * (1.0 - e))
    }

    /// Vertical shift for a line inside `self.first..=self.last`.
    pub fn self_line_dy(&self, line: usize) -> Pixels {
        if self.style == BlockAnimStyle::Stagger {
            // Keep the container box steady on `first` when multi-line, or glide smoothly.
            if line == self.first && self.is_container && self.last > self.first {
                let e = ease_out_quart((self.progress / 0.58).min(1.0));
                px(3.0 * (1.0 - e))
            } else {
                self.stagger_row_state(line).0
            }
        } else {
            self.self_dy
        }
    }

    /// Returns the `PaintPass` vertical offset for `line`:
    /// - `spawned_pass = false`: skips `first..=last` (`None`), shifts downstream lines by `downstream_dy`.
    /// - `spawned_pass = true`: paints only `first..=last` with `self_line_dy(line)`.
    pub fn line_shift(&self, line: usize, spawned_pass: bool) -> Option<Pixels> {
        let inside = (self.first..=self.last).contains(&line);
        if spawned_pass {
            inside.then(|| self.self_line_dy(line))
        } else if inside {
            None
        } else if line > self.last {
            Some(self.downstream_dy)
        } else {
            Some(Pixels::ZERO)
        }
    }

    /// Vertical shift for the caret on `caret_line`.
    pub fn caret_dy(&self, caret_line: usize) -> Pixels {
        if (self.first..=self.last).contains(&caret_line) {
            self.self_line_dy(caret_line)
        } else if caret_line > self.last {
            self.downstream_dy
        } else {
            Pixels::ZERO
        }
    }

    /// Vertical shift for floating block controls at editor-local `y`, or `None` to hide while clipping.
    pub fn control_dy(&self, y_local: Pixels, layout: &EditorLayout) -> Option<Pixels> {
        let Some(line) = layout.line_for_y(y_local) else {
            return Some(Pixels::ZERO);
        };
        if (self.first..=self.last).contains(&line) {
            if self.progress < 0.72
                && matches!(
                    self.style,
                    BlockAnimStyle::Clip | BlockAnimStyle::Wipe | BlockAnimStyle::Stagger
                )
            {
                None
            } else {
                Some(self.self_line_dy(line))
            }
        } else if line > self.last {
            Some(self.downstream_dy)
        } else {
            Some(Pixels::ZERO)
        }
    }

    /// Window-space `ContentMask` rectangle used for Pass 2 (painting the spawned block).
    pub fn clip_mask(&self, bounds: Bounds<Pixels>, line_height: Pixels) -> Bounds<Pixels> {
        let pad_x = px(14.0);
        let full_x = bounds.origin.x - pad_x;
        let full_w = bounds.size.width + pad_x * 2.0;
        let span_h = (self.span_bottom - self.span_top).max(px(2.0));
        let box_h = (self.box_bottom - self.box_top).max(px(2.0));

        // Horizontal rules animate horizontally across styles for a crisp divider feel.
        if self.kind == SpawnKind::Rule {
            let top = bounds.origin.y + self.span_top - px(4.0);
            let h = span_h + px(8.0);
            return match self.style {
                BlockAnimStyle::Spring => {
                    let e = ease_out_back(self.progress).clamp(0.0, 1.04);
                    let w = (bounds.size.width * e).min(bounds.size.width + px(12.0));
                    let cx = bounds.origin.x + bounds.size.width * 0.5;
                    Bounds::new(point(cx - w * 0.5, top), size(w.max(px(1.0)), h))
                }
                BlockAnimStyle::Pulse => Bounds::new(point(full_x, top), size(full_w, h)),
                _ => {
                    let e = ease_out_cubic(self.progress);
                    let w = (bounds.size.width * e).max(px(1.0));
                    Bounds::new(point(bounds.origin.x, top), size(w, h))
                }
            };
        }

        match self.style {
            BlockAnimStyle::Clip => {
                let e = ease_out_cubic(self.progress);
                let start_h = line_height.min(span_h);
                let cur_h = start_h + (span_h - start_h) * e + px(6.0);
                Bounds::new(
                    point(full_x, bounds.origin.y + self.span_top - px(2.0)),
                    size(full_w, cur_h.max(px(2.0))),
                )
            }
            BlockAnimStyle::Spring | BlockAnimStyle::Pulse => Bounds::new(
                point(full_x, bounds.origin.y + self.span_top - px(20.0)),
                size(full_w, span_h + px(40.0)),
            ),
            BlockAnimStyle::Wipe => {
                let e = ease_out_cubic(self.progress);
                if self.is_container {
                    let cur_bottom = self.box_top + box_h * e;
                    let extra_bottom = if e > 0.92 {
                        (self.span_bottom - self.box_bottom).max(Pixels::ZERO) + px(6.0)
                    } else {
                        px(2.0)
                    };
                    let top = bounds.origin.y + self.span_top - px(2.0);
                    let bottom = bounds.origin.y + cur_bottom + extra_bottom;
                    Bounds::new(
                        point(full_x, top),
                        size(full_w, (bottom - top).max(px(2.0))),
                    )
                } else {
                    let w = (bounds.size.width * e).max(px(2.0));
                    Bounds::new(
                        point(bounds.origin.x, bounds.origin.y + self.span_top - px(4.0)),
                        size(w, span_h + px(8.0)),
                    )
                }
            }
            BlockAnimStyle::Stagger => {
                let e_outer = ease_out_quart((self.progress / 0.58).min(1.0));
                let start_h = line_height.min(span_h);
                let cur_h = start_h + (span_h - start_h) * e_outer + px(8.0);
                Bounds::new(
                    point(full_x, bounds.origin.y + self.span_top - px(2.0)),
                    size(full_w, cur_h.max(px(2.0))),
                )
            }
            BlockAnimStyle::Off => Bounds::new(
                point(full_x, bounds.origin.y + self.span_top),
                size(full_w, span_h),
            ),
        }
    }

    /// Paints backdrops/halos behind the spawned block (before Pass 2).
    pub fn paint_underlay(&self, window: &mut Window, bounds: Bounds<Pixels>, palette: &Palette) {
        let dy = self.self_line_dy(self.first);
        let box_rect = Bounds::new(
            point(bounds.origin.x, bounds.origin.y + self.box_top + dy),
            size(
                bounds.size.width,
                (self.box_bottom - self.box_top).max(px(2.0)),
            ),
        );

        match self.style {
            BlockAnimStyle::Pulse => {
                let t = self.progress;
                let curve = if t < 0.18 {
                    t / 0.18
                } else {
                    (1.0 - (t - 0.18) / 0.82).powi(2)
                };
                if curve > 0.01 {
                    let halo_bounds = Bounds::new(
                        point(box_rect.origin.x - px(6.0), box_rect.origin.y - px(3.0)),
                        size(
                            box_rect.size.width + px(12.0),
                            box_rect.size.height + px(6.0),
                        ),
                    );
                    let mut halo = fill(
                        halo_bounds,
                        palette.selection.opacity(palette.selection.a * curve * 0.9),
                    );
                    halo.corner_radii = Corners::all(self.radius + px(4.0));
                    window.paint_quad(halo);
                }
            }
            BlockAnimStyle::Spring if self.is_container => {
                let bloom = (self.progress * std::f32::consts::PI).sin().max(0.0);
                if bloom > 0.01 {
                    let e_spring = ease_out_back(self.progress);
                    let dilate = px(((e_spring - 1.0) * 16.0).max(0.0));
                    let card = box_rect.dilate(dilate);
                    let radii = Corners::all(self.radius + dilate * 0.5);
                    let shadow_a = if palette.dark { 0.28 } else { 0.13 } * bloom;
                    window.paint_drop_shadows(
                        card,
                        radii,
                        &[BoxShadow {
                            color: hsla(0.0, 0.0, 0.0, shadow_a),
                            offset: point(Pixels::ZERO, px(4.0 * bloom)),
                            blur_radius: px(12.0 * bloom + 1.0),
                            spread_radius: Pixels::ZERO,
                            inset: false,
                        }],
                    );
                    if dilate > px(0.2) {
                        window.paint_quad(quad(
                            card,
                            radii,
                            hsla(0.0, 0.0, 0.0, 0.0),
                            Edges::all(px(1.0)),
                            palette.caret.opacity(0.28 * bloom),
                            BorderStyle::Solid,
                        ));
                    }
                }
            }
            _ => {}
        }
    }

    /// Paints fade veils, scan bars, or staggered row masks over the spawned block (inside `clip_mask`).
    pub fn paint_overlay(
        &self,
        window: &mut Window,
        layout: &EditorLayout,
        bounds: Bounds<Pixels>,
        clip: Bounds<Pixels>,
        metrics: &BlockMetrics,
        palette: &Palette,
    ) {
        let page_bg = Hsla {
            a: 1.0,
            ..palette.block_control_background
        };

        if self.fade_alpha > 0.005 {
            window.paint_quad(fill(clip, page_bg.opacity(self.fade_alpha)));
        }

        match self.style {
            BlockAnimStyle::Wipe => {
                let t = self.progress;
                if self.is_container {
                    let e = ease_out_cubic(t);
                    let box_h = (self.box_bottom - self.box_top).max(px(2.0));
                    let cur_h = box_h * e;
                    let top = bounds.origin.y + self.box_top;
                    let visible_box = Bounds::new(
                        point(bounds.origin.x, top),
                        size(bounds.size.width, cur_h.max(px(2.0))),
                    );

                    // Soft leading-edge veil just above the scan bar
                    let feather_h = px(10.0).min(cur_h);
                    let feather_a = (1.0 - t) * 0.45;
                    if feather_a > 0.01 && feather_h > px(1.0) {
                        window.paint_quad(fill(
                            Bounds::new(
                                point(bounds.origin.x, top + cur_h - feather_h),
                                size(bounds.size.width, feather_h),
                            ),
                            page_bg.opacity(feather_a),
                        ));
                    }

                    // Glowing accent border ring around the revealed portion
                    let ring_alpha = (t.powf(0.6) * std::f32::consts::PI).sin().max(0.0) * 0.55;
                    if ring_alpha > 0.01 {
                        window.paint_quad(quad(
                            visible_box,
                            Corners::all(self.radius),
                            hsla(0.0, 0.0, 0.0, 0.0),
                            Edges::all(px(1.5)),
                            palette.caret.opacity(ring_alpha),
                            BorderStyle::Solid,
                        ));
                    }

                    // Crisp primary scan line along the bottom reveal edge
                    let bar_alpha = if t < 0.78 {
                        0.85
                    } else {
                        ((1.0 - t) / 0.22).max(0.0) * 0.85
                    };
                    if bar_alpha > 0.01 {
                        let inset = self.radius * 0.5;
                        let mut bar = fill(
                            Bounds::new(
                                point(bounds.origin.x + inset, (top + cur_h - px(1.5)).max(top)),
                                size((bounds.size.width - inset * 2.0).max(Pixels::ZERO), px(2.0)),
                            ),
                            palette.caret.opacity(bar_alpha),
                        );
                        bar.corner_radii = Corners::all(px(1.0));
                        window.paint_quad(bar);
                    }
                } else {
                    // Horizontal wipe leading glow tip for dividers & inline blocks
                    let tip_alpha = (1.0 - t) * 0.75;
                    if tip_alpha > 0.01 {
                        let right = clip.right();
                        window.paint_quad(fill(
                            Bounds::new(
                                point((right - px(10.0)).max(clip.left()), clip.top()),
                                size(px(10.0), clip.size.height),
                            ),
                            palette.caret.opacity(tip_alpha * 0.22),
                        ));
                    }
                }
            }
            BlockAnimStyle::Stagger => {
                for &idx in &self.visible_line_indices {
                    let (_, row_fade) = self.stagger_row_state(idx);
                    if row_fade <= 0.01 {
                        continue;
                    }
                    let line = &layout.lines[idx];
                    let dy = self.self_line_dy(idx);
                    let row_top = bounds.origin.y + line.y + dy;

                    match self.surface {
                        ContainerSurface::Code => {
                            let inner = blend_over(page_bg, palette.code_block_background);
                            let y = (row_top + line.pad_top - px(1.0))
                                .max(bounds.origin.y + self.box_top + px(1.5));
                            let bottom = (row_top + line.height - line.pad_bottom + px(1.0))
                                .min(bounds.origin.y + self.box_bottom - px(1.5));
                            if bottom > y {
                                window.paint_quad(fill(
                                    Bounds::new(
                                        point(bounds.origin.x + px(1.5), y),
                                        size(
                                            (bounds.size.width - px(3.0)).max(Pixels::ZERO),
                                            bottom - y,
                                        ),
                                    ),
                                    inner.opacity(row_fade),
                                ));
                            }
                        }
                        ContainerSurface::Callout(color) => {
                            let (_, bg, _) = callout_colors(color, palette.dark);
                            let inner = blend_over(page_bg, bg);
                            let inset_left = metrics.callout_bar_width + px(3.0);
                            let y = (row_top + line.pad_top - px(1.0))
                                .max(bounds.origin.y + self.box_top + px(1.5));
                            let bottom = (row_top + line.height - line.pad_bottom + px(1.0))
                                .min(bounds.origin.y + self.box_bottom - px(1.5));
                            if bottom > y {
                                window.paint_quad(fill(
                                    Bounds::new(
                                        point(bounds.origin.x + inset_left, y),
                                        size(
                                            (bounds.size.width - inset_left - px(1.5))
                                                .max(Pixels::ZERO),
                                            bottom - y,
                                        ),
                                    ),
                                    inner.opacity(row_fade),
                                ));
                            }
                        }
                        ContainerSurface::Table => {
                            if let Some(table) = &line.table
                                && !table.delimiter
                            {
                                let cell_bg = if table.header {
                                    blend_over(page_bg, palette.table_header_background)
                                } else {
                                    page_bg
                                };
                                let top = row_top + line.table_handle_band + px(1.0);
                                let h = (line.height - line.table_handle_band - px(2.0))
                                    .max(Pixels::ZERO);
                                let mut left = bounds.origin.x;
                                for &w in table.columns.iter() {
                                    if w > px(2.0) && h > Pixels::ZERO {
                                        window.paint_quad(fill(
                                            Bounds::new(
                                                point(left + px(1.0), top),
                                                size(w - px(2.0), h),
                                            ),
                                            cell_bg.opacity(row_fade),
                                        ));
                                    }
                                    left += w;
                                }
                            }
                        }
                        ContainerSurface::Plain => {
                            window.paint_quad(fill(
                                Bounds::new(
                                    point(bounds.origin.x - px(4.0), row_top),
                                    size(bounds.size.width + px(8.0), line.height),
                                ),
                                page_bg.opacity(row_fade),
                            ));
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

/// Duration of a Callout fold/unfold transition (seconds).
const CALLOUT_FOLD_DURATION: f32 = 0.170;

/// Active fold or unfold transition for a single Callout card.
#[derive(Clone)]
pub(crate) struct CalloutFoldAnim {
    /// Byte offset of the callout's opening header line.
    pub start: usize,
    /// `true` when collapsing, `false` when expanding.
    pub folding: bool,
    /// Layout snapshot from before the toggle (provides shaped body lines while collapsing).
    pub prev_layout: Rc<EditorLayout>,
    /// Visual card bottom right before this toggle started (supports smooth mid-flight reversal).
    pub from_bottom: Pixels,
    /// Total layout height right before this toggle started.
    pub prev_total_height: Pixels,
    /// Linear progress `0.0..=1.0`.
    pub progress: f32,
    /// `true` before frame 0 has been painted.
    pub fresh: bool,
}

impl CalloutFoldAnim {
    pub fn new(
        start: usize,
        folding: bool,
        prev_layout: Rc<EditorLayout>,
        from_bottom: Pixels,
        prev_total_height: Pixels,
    ) -> Self {
        Self {
            start,
            folding,
            prev_layout,
            from_bottom,
            prev_total_height,
            progress: 0.0,
            fresh: true,
        }
    }

    /// Advances the animation for one paint frame. Returns `true` while still animating.
    pub fn advance_frame(&mut self, dt: f32) -> bool {
        if self.fresh {
            self.fresh = false;
            return true;
        }
        self.progress = (self.progress + dt / CALLOUT_FOLD_DURATION).min(1.0);
        self.progress < 1.0
    }
}

/// Per-frame resolved geometry for an active [`CalloutFoldAnim`].
pub(crate) struct FoldPreview {
    pub start: usize,
    pub folding: bool,
    pub first: usize,
    pub last: usize,
    pub color: diana_core::callout::CalloutColor,
    pub header_bottom: Pixels,
    pub cur_bottom: Pixels,
    pub downstream_dy: Pixels,
    pub body_dy: Pixels,
    pub body_fade: f32,
    /// `0.0` = collapsed (`>`), `1.0` = expanded (`v`).
    pub chevron_open: f32,
    pub prev_layout: Rc<EditorLayout>,
    pub prev_body_range: Option<(usize, usize)>,
}

impl FoldPreview {
    pub fn resolve(anim: &CalloutFoldAnim, layout: &EditorLayout) -> Option<Self> {
        let cur = layout
            .callout_boxes
            .iter()
            .find(|c| c.start == anim.start)?;
        if cur.last <= cur.first {
            return None;
        }
        let e = ease_out_cubic(anim.progress.clamp(0.0, 1.0));
        let cur_bottom = anim.from_bottom + (cur.bottom - anim.from_bottom) * e;
        let delta_total = layout.total_height - anim.prev_total_height;
        let downstream_dy = -delta_total * (1.0 - e);
        let (body_dy, body_fade, chevron_open) = if anim.folding {
            (-px(4.0 * e), 0.72 * e, 1.0 - e)
        } else {
            (-px(4.0 * (1.0 - e)), 0.65 * (1.0 - e), e)
        };
        let prev_body_range = anim
            .prev_layout
            .callout_boxes
            .iter()
            .find(|c| c.start == anim.start && c.last > c.first)
            .map(|c| (c.first + 1, c.last));

        Some(Self {
            start: anim.start,
            folding: anim.folding,
            first: cur.first,
            last: cur.last,
            color: cur.color,
            header_bottom: cur.header_bottom,
            cur_bottom,
            downstream_dy,
            body_dy,
            body_fade,
            chevron_open,
            prev_layout: anim.prev_layout.clone(),
            prev_body_range,
        })
    }

    /// Vertical shift for Pass 1 (`paint_document`): skips unfolding body lines (painted in the
    /// clipped body pass) and shifts all lines below the callout by `downstream_dy`.
    pub fn line_shift(&self, line: usize) -> Option<Pixels> {
        if !self.folding && line > self.first && line <= self.last {
            None
        } else if line > self.last {
            Some(self.downstream_dy)
        } else {
            Some(Pixels::ZERO)
        }
    }

    pub fn caret_dy(&self, caret_line: usize) -> Pixels {
        if caret_line > self.last {
            self.downstream_dy
        } else if !self.folding && caret_line > self.first && caret_line <= self.last {
            self.body_dy
        } else {
            Pixels::ZERO
        }
    }

    pub fn control_dy(&self, y_local: Pixels, layout: &EditorLayout) -> Option<Pixels> {
        let Some(line) = layout.line_for_y(y_local) else {
            return Some(Pixels::ZERO);
        };
        if line > self.last {
            Some(self.downstream_dy)
        } else {
            Some(Pixels::ZERO)
        }
    }

    /// Clip rectangle for the Callout body area in window coordinates.
    pub fn body_clip(&self, bounds: Bounds<Pixels>) -> Bounds<Pixels> {
        let top = bounds.origin.y + self.header_bottom;
        let bottom = (bounds.origin.y + self.cur_bottom - px(2.0)).max(top);
        Bounds::new(
            point(bounds.origin.x + px(1.0), top),
            size(
                (bounds.size.width - px(2.0)).max(Pixels::ZERO),
                bottom - top,
            ),
        )
    }

    /// Paints the subtle interior-matched fade veil over the clipped Callout body.
    pub fn paint_body_fade(
        &self,
        window: &mut Window,
        clip: Bounds<Pixels>,
        metrics: &BlockMetrics,
        palette: &Palette,
    ) {
        if self.body_fade <= 0.01 || clip.size.height <= Pixels::ZERO {
            return;
        }
        let page_bg = Hsla {
            a: 1.0,
            ..palette.block_control_background
        };
        let (_, bg, _) = callout_colors(self.color, palette.dark);
        let inner = blend_over(page_bg, bg);
        let inset_left = metrics.callout_bar_width + px(3.0);
        let veil = Bounds::new(
            point(clip.origin.x + inset_left, clip.origin.y),
            size(
                (clip.size.width - inset_left - px(1.0)).max(Pixels::ZERO),
                clip.size.height,
            ),
        );
        window.paint_quad(fill(veil, inner.opacity(self.body_fade)));
    }
}

/// Exit animation style for a deleted block (subset of [`BlockAnimStyle`]: Clip or Spring).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DeleteStyle {
    Clip,
    Spring,
}

impl DeleteStyle {
    pub const fn from_block_anim(style: BlockAnimStyle) -> Option<Self> {
        match style {
            BlockAnimStyle::Off => None,
            BlockAnimStyle::Spring => Some(Self::Spring),
            BlockAnimStyle::Clip
            | BlockAnimStyle::Wipe
            | BlockAnimStyle::Stagger
            | BlockAnimStyle::Pulse => Some(Self::Clip),
        }
    }

    pub const fn duration_secs(self) -> f32 {
        match self {
            Self::Clip => 0.165,
            Self::Spring => 0.210,
        }
    }
}

/// Cap on the vertical collapse distance when deleting very tall blocks so the transition stays
/// snappy rather than dragging hundreds of pixels across the screen.
const MAX_DELETE_COLLAPSE: f32 = 360.0;

/// Active block deletion exit animation stored inside [`super::EditorAnim`].
#[derive(Clone)]
pub(crate) struct BlockDelete {
    /// Layout snapshot taken right before the deletion edit.
    pub prev_layout: Rc<EditorLayout>,
    /// Inclusive line range of the deleted block in `prev_layout`.
    pub prev_first: usize,
    pub prev_last: usize,
    /// First line index in the *new* layout that lies below the deletion site.
    pub after_line: usize,
    /// Vertical span of the deleted block in `prev_layout` (editor-local Y).
    pub span_top: Pixels,
    pub span_bottom: Pixels,
    /// Total layout height before the deletion edit.
    pub prev_total_height: Pixels,
    /// Locked downstream collapse distance computed on the first post-deletion frame.
    pub locked_removed: Option<Pixels>,
    /// Linear progress `0.0..=1.0`.
    pub progress: f32,
    /// `true` before frame 0 has been painted at `progress = 0.0`.
    pub fresh: bool,
    pub style: DeleteStyle,
}

impl BlockDelete {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        prev_layout: Rc<EditorLayout>,
        prev_first: usize,
        prev_last: usize,
        after_line: usize,
        span_top: Pixels,
        span_bottom: Pixels,
        style: BlockAnimStyle,
    ) -> Option<Self> {
        let style = DeleteStyle::from_block_anim(style)?;
        if prev_first > prev_last || prev_last >= prev_layout.lines.len() {
            return None;
        }
        let prev_total_height = prev_layout.total_height;
        Some(Self {
            prev_layout,
            prev_first,
            prev_last,
            after_line,
            span_top,
            span_bottom,
            prev_total_height,
            locked_removed: None,
            progress: 0.0,
            fresh: true,
            style,
        })
    }

    /// Advances the animation for one paint frame. Returns `true` while still animating.
    pub fn advance_frame(&mut self, dt: f32) -> bool {
        if self.fresh {
            self.fresh = false;
            return true;
        }
        self.step(dt)
    }

    /// Steps progress forward by `dt` seconds. Returns `true` while still animating.
    pub fn step(&mut self, dt: f32) -> bool {
        let dur = self.style.duration_secs();
        self.progress = (self.progress + dt / dur).min(1.0);
        self.progress < 1.0
    }
}

/// Per-frame resolved geometry for an active [`BlockDelete`].
pub(crate) struct DeletePreview {
    pub prev_layout: Rc<EditorLayout>,
    pub prev_first: usize,
    pub prev_last: usize,
    pub after_line: usize,
    pub span_top: Pixels,
    pub visible_height: Pixels,
    pub inset_x: Pixels,
    pub self_dy: Pixels,
    pub downstream_dy: Pixels,
    pub fade_alpha: f32,
}

impl DeletePreview {
    pub fn resolve(delete: &mut BlockDelete, cur_layout: &EditorLayout) -> Option<Self> {
        let span_h = (delete.span_bottom - delete.span_top)
            .max(Pixels::ZERO)
            .min(px(MAX_DELETE_COLLAPSE));
        if span_h <= Pixels::ZERO {
            return None;
        }
        let removed = *delete.locked_removed.get_or_insert_with(|| {
            (delete.prev_total_height - cur_layout.total_height)
                .max(Pixels::ZERO)
                .min(px(MAX_DELETE_COLLAPSE))
        });
        let e = ease_out_cubic(delete.progress.clamp(0.0, 1.0));
        let visible_height = span_h * (1.0 - e);
        let downstream_dy = removed * (1.0 - e);
        let (self_dy, inset_x, fade_alpha) = match delete.style {
            DeleteStyle::Clip => (-px(6.0 * e), Pixels::ZERO, 0.92 * e),
            DeleteStyle::Spring => (-px(4.0 * e), px(6.0 * e), 0.90 * e),
        };
        Some(Self {
            prev_layout: delete.prev_layout.clone(),
            prev_first: delete.prev_first,
            prev_last: delete.prev_last,
            after_line: delete.after_line,
            span_top: delete.span_top,
            visible_height,
            inset_x,
            self_dy,
            downstream_dy,
            fade_alpha,
        })
    }

    /// Vertical displacement applied to line `line` during either the main pass (`delete_pass =
    /// false`, shifting downstream lines upward smoothly) or the ghost exit pass (`delete_pass =
    /// true`, painting only `prev_first..=prev_last` from `prev_layout`).
    pub fn line_shift(&self, line: usize, delete_pass: bool) -> Option<Pixels> {
        if delete_pass {
            (self.prev_first..=self.prev_last)
                .contains(&line)
                .then_some(self.self_dy)
        } else if line >= self.after_line {
            Some(self.downstream_dy)
        } else {
            Some(Pixels::ZERO)
        }
    }

    /// Clip rectangle (in window coordinates) for the collapsing deleted block.
    pub fn clip_mask(&self, bounds: Bounds<Pixels>) -> Bounds<Pixels> {
        let left = bounds.origin.x - px(4.0) + self.inset_x;
        let width = (bounds.size.width + px(8.0) - self.inset_x * 2.0).max(Pixels::ZERO);
        Bounds::new(
            point(left, bounds.origin.y + self.span_top),
            size(width, self.visible_height.max(Pixels::ZERO)),
        )
    }

    /// Paints a page-background veil over the collapsing block so text, borders, and images fade
    /// smoothly into the page.
    pub fn paint_fade(&self, window: &mut Window, clip: Bounds<Pixels>, palette: &Palette) {
        if self.fade_alpha <= 0.01 || clip.size.height <= Pixels::ZERO {
            return;
        }
        let page_bg = Hsla {
            a: 1.0,
            ..palette.block_control_background
        };
        window.paint_quad(fill(clip, page_bg.opacity(self.fade_alpha)));
    }

    pub fn caret_dy(&self, line: usize) -> Pixels {
        if line >= self.after_line {
            self.downstream_dy
        } else {
            Pixels::ZERO
        }
    }

    pub fn control_dy(&self, y_local: Pixels, layout: &EditorLayout) -> Option<Pixels> {
        let line = layout.line_for_y(y_local)?;
        Some(self.caret_dy(line))
    }
}

pub(crate) fn ease_out_cubic(t: f32) -> f32 {
    let inv = 1.0 - t.clamp(0.0, 1.0);
    1.0 - inv * inv * inv
}

pub(crate) fn ease_out_quart(t: f32) -> f32 {
    let inv = 1.0 - t.clamp(0.0, 1.0);
    let sq = inv * inv;
    1.0 - sq * sq
}

pub(crate) fn ease_out_back(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    let c1 = 1.85;
    let c3 = c1 + 1.0;
    let u = t - 1.0;
    1.0 + c3 * u * u * u + c1 * u * u
}

/// Alpha-composites `over` onto an opaque `base` in RGB space and returns the resulting opaque [`Hsla`].
fn blend_over(base: Hsla, over: Hsla) -> Hsla {
    let (br, bg, bb) = hsl_to_rgb(base.h, base.s, base.l);
    let (or, og, ob) = hsl_to_rgb(over.h, over.s, over.l);
    let a = over.a.clamp(0.0, 1.0);
    let r = br * (1.0 - a) + or * a;
    let g = bg * (1.0 - a) + og * a;
    let b = bb * (1.0 - a) + ob * a;
    let (h, s, l) = rgb_to_hsl(r, g, b);
    hsla(h, s, l, 1.0)
}

fn hsl_to_rgb(h: f32, s: f32, l: f32) -> (f32, f32, f32) {
    if s <= 1e-5 {
        return (l, l, l);
    }
    let q = if l < 0.5 {
        l * (1.0 + s)
    } else {
        l + s - l * s
    };
    let p = 2.0 * l - q;
    let hue = |mut t: f32| {
        if t < 0.0 {
            t += 1.0;
        }
        if t > 1.0 {
            t -= 1.0;
        }
        if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        }
    };
    let h = h.rem_euclid(1.0);
    (hue(h + 1.0 / 3.0), hue(h), hue(h - 1.0 / 3.0))
}

fn rgb_to_hsl(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) * 0.5;
    let d = max - min;
    if d <= 1e-5 {
        return (0.0, 0.0, l);
    }
    let s = if l > 0.5 {
        d / (2.0 - max - min)
    } else {
        d / (max + min)
    };
    let h = if (max - r).abs() <= 1e-6 {
        ((g - b) / d + if g < b { 6.0 } else { 0.0 }) / 6.0
    } else if (max - g).abs() <= 1e-6 {
        ((b - r) / d + 2.0) / 6.0
    } else {
        ((r - g) / d + 4.0) / 6.0
    };
    (h.rem_euclid(1.0), s.clamp(0.0, 1.0), l.clamp(0.0, 1.0))
}

/// Hash of a block's trimmed text used to match stationary neighbors across a block drop for FLIP.
pub(crate) fn block_text_hash(text: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    text.trim().hash(&mut h);
    h.finish()
}

/// Paint-only settle-in + neighbor FLIP animation played right after releasing a block drag.
pub(crate) struct BlockDropAnim {
    elapsed: f32,
    release_origin: gpui::Point<Pixels>,
    moved_start_byte: usize,
    old_neighbors: Vec<(u64, Pixels)>,
    flash: bool,
    resolved: bool,
    moved_lines: Option<(usize, usize)>,
    moved_top: Pixels,
    moved_bottom: Pixels,
    init_dx: Pixels,
    init_dy: Pixels,
    flip_ranges: Vec<(usize, usize, Pixels)>,
}

/// Snapshot of [`BlockDropAnim`] for one frame's paint pass.
pub(crate) struct DropSettlePreview {
    pub(crate) moved_first: usize,
    pub(crate) moved_last: usize,
    pub(crate) moved_top: Pixels,
    pub(crate) moved_bottom: Pixels,
    pub(crate) moved_dx: Pixels,
    pub(crate) moved_dy: Pixels,
    /// Remaining glide fraction `1.0 -> 0.0` (used for the fading settle shadow).
    pub(crate) glide_rem: f32,
    /// Subtle landing glow alpha `0.12 -> 0.0` over the block's final home.
    pub(crate) flash_alpha: f32,
    flip_ranges: Vec<(usize, usize, Pixels)>,
}

impl DropSettlePreview {
    /// True while the moved block is still gliding from its release coordinates into place.
    pub(crate) fn gliding(&self) -> bool {
        self.glide_rem > 0.005
    }

    pub(crate) fn line_shift(&self, line: usize, gliding_pass: bool) -> Option<Pixels> {
        let is_moved = line >= self.moved_first && line <= self.moved_last;
        if gliding_pass {
            return is_moved.then_some(self.moved_dy);
        }
        if is_moved && self.gliding() {
            return None;
        }
        for &(first, last, dy) in &self.flip_ranges {
            if line >= first && line <= last {
                return Some(dy);
            }
        }
        Some(Pixels::ZERO)
    }
}

impl BlockDropAnim {
    const SETTLE_DURATION: f32 = 0.18;
    const FLIP_DURATION: f32 = 0.16;
    const FLASH_DURATION: f32 = 0.24;

    pub(crate) fn new(
        release_origin: gpui::Point<Pixels>,
        moved_start_byte: usize,
        old_neighbors: Vec<(u64, Pixels)>,
        flash: bool,
    ) -> Self {
        Self {
            elapsed: 0.0,
            release_origin,
            moved_start_byte,
            old_neighbors,
            flash,
            resolved: false,
            moved_lines: None,
            moved_top: Pixels::ZERO,
            moved_bottom: Pixels::ZERO,
            init_dx: Pixels::ZERO,
            init_dy: Pixels::ZERO,
            flip_ranges: Vec::new(),
        }
    }

    /// Resolves target block & neighbor FLIP ranges against the post-drop layout and advances one
    /// frame. Returns `(preview, still_moving)`.
    pub(crate) fn step(
        &mut self,
        dt: f32,
        layout: &EditorLayout,
        text: &str,
        bounds_origin: gpui::Point<Pixels>,
    ) -> (Option<DropSettlePreview>, bool) {
        if !self.resolved {
            self.resolved = true;
            let Some(line_idx) = layout.line_for_index(self.moved_start_byte) else {
                return (None, false);
            };
            let Some(block) = layout
                .block_boxes
                .iter()
                .find(|b| b.first <= line_idx && line_idx <= b.last)
            else {
                return (None, false);
            };
            let Some((m_first, m_last, m_top, m_bottom)) = layout.block_visual_span(block.index)
            else {
                return (None, false);
            };
            self.moved_lines = Some((m_first, m_last));
            self.moved_top = m_top;
            self.moved_bottom = m_bottom;
            self.init_dx = (self.release_origin.x - bounds_origin.x).clamp(px(-320.0), px(320.0));
            self.init_dy =
                (self.release_origin.y - (bounds_origin.y + m_top)).clamp(px(-360.0), px(360.0));

            let mut cursor = 0usize;
            for b in &layout.block_boxes {
                if b.first >= m_first && b.last <= m_last {
                    continue;
                }
                let start = layout.lines[b.first].start;
                let last_line = &layout.lines[b.last];
                let end = (last_line.start + last_line.len).min(text.len());
                let h = block_text_hash(&text[start..end]);
                if let Some(rel) = self.old_neighbors[cursor..]
                    .iter()
                    .position(|&(oh, _)| oh == h)
                {
                    let old_y = self.old_neighbors[cursor + rel].1;
                    cursor += rel + 1;
                    let dy = (old_y - b.top).clamp(px(-260.0), px(260.0));
                    if dy.abs() > px(0.5) {
                        self.flip_ranges.push((b.first, b.last, dy));
                    }
                }
            }
        }

        let Some((moved_first, moved_last)) = self.moved_lines else {
            return (None, false);
        };
        self.elapsed += dt;
        let total = if self.flash {
            Self::FLASH_DURATION
        } else {
            Self::SETTLE_DURATION
        };
        if self.elapsed >= total {
            return (None, false);
        }
        let settle_t = (self.elapsed / Self::SETTLE_DURATION).min(1.0);
        let glide_rem = 1.0 - ease_out_cubic(settle_t);
        let flip_t = (self.elapsed / Self::FLIP_DURATION).min(1.0);
        let flip_rem = 1.0 - ease_out_cubic(flip_t);
        // Gentle bell-shaped arrival glow that fades in as the block settles and fades out softly,
        // avoiding any sudden flash on the release frame.
        let flash_alpha = if self.flash {
            let ft = (self.elapsed / Self::FLASH_DURATION).min(1.0);
            (ft * std::f32::consts::PI).sin().max(0.0) * 0.065
        } else {
            0.0
        };
        let flip_ranges = self
            .flip_ranges
            .iter()
            .filter_map(|&(first, last, dy)| {
                let cur = dy * flip_rem;
                (cur.abs() > px(0.25)).then_some((first, last, cur))
            })
            .collect();
        let preview = DropSettlePreview {
            moved_first,
            moved_last,
            moved_top: self.moved_top,
            moved_bottom: self.moved_bottom,
            moved_dx: self.init_dx * glide_rem,
            moved_dy: self.init_dy * glide_rem,
            glide_rem,
            flash_alpha,
            flip_ranges,
        };
        (Some(preview), true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn style_ids_round_trip() {
        for &style in BlockAnimStyle::ALL {
            assert_eq!(BlockAnimStyle::from_id(style.id()), Some(style));
        }
        assert_eq!(BlockAnimStyle::from_id("unknown"), None);
        assert_eq!(BlockAnimStyle::default(), BlockAnimStyle::Clip);
    }

    #[test]
    fn curves_start_at_zero_end_at_one_and_spring_overshoots() {
        for f in [ease_out_cubic, ease_out_quart, ease_out_back] {
            assert!((f(0.0) - 0.0).abs() < 1e-5);
            assert!((f(1.0) - 1.0).abs() < 1e-5);
        }
        assert!(ease_out_back(0.55) > 1.0, "spring curve should overshoot");
    }

    #[test]
    fn spawn_respects_off_and_steps_to_completion() {
        assert!(
            BlockSpawn::new(0, SpawnKind::Container, None, px(24.0), BlockAnimStyle::Off).is_none()
        );
        let mut s = BlockSpawn::new(
            12,
            SpawnKind::Container,
            Some(px(100.0)),
            px(24.0),
            BlockAnimStyle::Clip,
        )
        .expect("enabled style creates spawn");
        assert!(s.step(0.05));
        assert!(s.progress > 0.0 && s.progress < 1.0);
        assert!(!s.step(1.0));
        assert_eq!(s.progress, 1.0);
    }

    #[test]
    fn blend_over_preserves_transparent_and_opaque_extremes() {
        let base = hsla(0.6, 0.2, 0.15, 1.0);
        let transparent = hsla(0.1, 0.8, 0.5, 0.0);
        let out_zero = blend_over(base, transparent);
        assert!((out_zero.l - base.l).abs() < 1e-4);

        let solid = hsla(0.3, 0.5, 0.7, 1.0);
        let out_full = blend_over(base, solid);
        assert!((out_full.h - solid.h).abs() < 1e-3);
        assert!((out_full.s - solid.s).abs() < 1e-3);
        assert!((out_full.l - solid.l).abs() < 1e-3);
    }

    #[test]
    fn delete_style_maps_to_clip_spring_or_off() {
        assert_eq!(DeleteStyle::from_block_anim(BlockAnimStyle::Off), None);
        assert_eq!(
            DeleteStyle::from_block_anim(BlockAnimStyle::Spring),
            Some(DeleteStyle::Spring)
        );
        for style in [
            BlockAnimStyle::Clip,
            BlockAnimStyle::Wipe,
            BlockAnimStyle::Stagger,
            BlockAnimStyle::Pulse,
        ] {
            assert_eq!(DeleteStyle::from_block_anim(style), Some(DeleteStyle::Clip));
        }
    }
}
