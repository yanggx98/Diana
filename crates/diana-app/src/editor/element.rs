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

#[path = "paint/mod.rs"]
mod paint;

pub use paint::HighlightPreview;
pub(crate) use paint::paint_list_diamond;
use paint::*;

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
    layout_version: u64,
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

/// Asks gpui to load the local images in `wanted` and records what came back. Addresses that
/// are not local files fail at once without any I/O. Local `.svg` files are returned in
/// `svg_loads` so `Editor::queue_svg_images` can read, inspect for Diana canvas metadata, and
/// rasterize them off the UI thread without stale asset-cache retention.
fn load_images(
    images: &Rc<std::cell::RefCell<ImageStore>>,
    wanted: Vec<String>,
    dark: bool,
    stroke_feel: diana_core::canvas::StrokeFeel,
    stroke_brush: diana_core::canvas::StrokeBrush,
    window: &mut Window,
    cx: &mut gpui::App,
) -> (bool, Vec<(String, std::path::PathBuf, u64)>) {
    let base = images.borrow().base_dir.clone();
    let mut changed = images
        .borrow_mut()
        .sync_theme(dark, stroke_feel, stroke_brush);
    let mut svg_loads = Vec::new();
    for source in wanted {
        if matches!(
            images.borrow().get(&source),
            Some(ImageState::Ready { .. } | ImageState::Failed)
        ) {
            continue;
        }
        match base.as_deref().and_then(|b| image::resolve(b, &source)) {
            None => {
                changed |= images.borrow_mut().set(&source, ImageState::Failed);
            }
            Some(path) if image::is_svg_path(&path) => {
                if !matches!(images.borrow().get(&source), Some(ImageState::Loading)) {
                    let generation = images.borrow_mut().begin_svg_load(&source);
                    svg_loads.push((source, path, generation));
                    changed = true;
                }
            }
            Some(path) => {
                let resource = Resource::Path(Arc::from(path.as_path()));
                let state = match window.use_asset::<ImageAssetLoader>(&resource, cx) {
                    Some(Ok(data)) => {
                        let natural = data.size(0);
                        let scale = window.scale_factor();
                        ImageState::Ready {
                            size: (
                                natural.width.0 as f32 / scale,
                                natural.height.0 as f32 / scale,
                            ),
                            data,
                            is_svg: false,
                            editable_canvas: false,
                        }
                    }
                    Some(Err(_)) => ImageState::Failed,
                    None => ImageState::Loading,
                };
                changed |= images.borrow_mut().set(&source, state);
            }
        }
    }
    (changed, svg_loads)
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
        let layout_version = editor.version;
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
            // Scrollbar drag or other external scroll: gently fade out the typewriter focus veil
            // and refresh the host so the outline scroll-spy stays in sync.
            editor.anim.borrow_mut().focus_dim.yield_to_browse();
            window.refresh();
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
        let (mut needs_refresh, svg_loads) = load_images(
            &images,
            wanted,
            palette.dark,
            palette.canvas_stroke_feel,
            palette.canvas_stroke_brush,
            window,
            cx,
        );
        if !svg_loads.is_empty() {
            let scale = window.scale_factor();
            let dark = palette.dark;
            let stroke_feel = palette.canvas_stroke_feel;
            let stroke_brush = palette.canvas_stroke_brush;
            self.editor.update(cx, |e, cx| {
                e.queue_svg_images(svg_loads, scale, dark, stroke_feel, stroke_brush, cx)
            });
        }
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
            layout_version,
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
        let layout_version = prepaint.layout_version;
        let scroll_y = prepaint.scroll_y;
        self.editor.update(cx, |editor, _| {
            editor.layout = Some(layout);
            editor.layout_version = layout_version;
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
