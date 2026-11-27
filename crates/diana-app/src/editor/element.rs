//! The element that measures, paints and registers input for an [`Editor`].

use std::{rc::Rc, sync::Arc};

use diana_core::display::{CodeLine, reveal_signature};
use gpui::{
    AvailableSpace, BorderStyle, Bounds, ContentMask, Corners, DispatchPhase, Edges, Element,
    ElementId, ElementInputHandler, Entity, GlobalElementId, InspectorElementId, LayoutId,
    MouseMoveEvent, PaintQuad, PathBuilder, Pixels, Point, Size, Style, TextAlign, Window, fill,
    hsla, point, px, quad, relative, size,
};
use gpui::{ImageAssetLoader, Resource};

use super::{
    Editor,
    image::{self, ImageState, ImageStore},
    layout::{EditorLayout, LayoutInput, LineLayout, TextSetup, Visible},
    style::{BlockMetrics, Palette},
};

pub(crate) struct EditorElement {
    pub editor: Entity<Editor>,
}

pub(crate) struct Prepaint {
    layout: Rc<EditorLayout>,
    search_matches: Vec<PaintQuad>,
    selection: Vec<PaintQuad>,
    caret: Option<PaintQuad>,
    /// The outer scroll offset this frame's bounds were laid out with.
    scroll_y: Pixels,
    metrics: BlockMetrics,
    palette: Palette,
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
fn paint_checkbox(
    window: &mut Window,
    origin: Point<Pixels>,
    slot: Pixels,
    line_height: Pixels,
    checked: bool,
    palette: &Palette,
) {
    let side = (line_height * 0.62).min(slot.max(px(12.0)));
    let top_left = point(
        origin.x + (slot - side) * 0.5,
        origin.y + (line_height - side) * 0.5,
    );
    let bounds = Bounds::new(top_left, size(side, side));
    let transparent = hsla(0.0, 0.0, 0.0, 0.0);
    if checked {
        window.paint_quad(quad(
            bounds,
            px(3.0),
            palette.checkbox,
            Edges::all(Pixels::ZERO),
            transparent,
            BorderStyle::Solid,
        ));
        let mut tick = PathBuilder::stroke(px(1.8));
        let at = |fx: f32, fy: f32| point(top_left.x + side * fx, top_left.y + side * fy);
        tick.move_to(at(0.24, 0.52));
        tick.line_to(at(0.43, 0.70));
        tick.line_to(at(0.76, 0.32));
        if let Ok(path) = tick.build() {
            window.paint_path(path, palette.checkbox_check);
        }
    } else {
        window.paint_quad(quad(
            bounds,
            px(3.0),
            transparent,
            Edges::all(px(1.5)),
            palette.marker,
            BorderStyle::Solid,
        ));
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

fn text_setup(window: &Window, editor: &Editor) -> TextSetup {
    let style = window.text_style();
    TextSetup {
        font: style.font(),
        mono_font: gpui::font("Consolas"),
        font_size: style.font_size.to_pixels(window.rem_size()),
        color: style.color,
        line_height: window.line_height(),
        palette: editor.palette,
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
) -> Rc<EditorLayout> {
    let spans = editor.spans();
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
        selection,
        reveal,
        images: Some(&images),
        visible,
        force,
    };
    editor.cache.borrow_mut().layout(&input, window)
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
        let setup = text_setup(window, self.editor.read(cx));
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
            let layout = layout_for(editor, width, &setup, visible, &[], window);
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
        let setup = text_setup(window, editor);
        let selection = editor.doc.selection();
        let visible = visible_range(editor, Some(bounds.origin.y));
        let layout = layout_for(
            editor,
            bounds.size.width,
            &setup,
            visible,
            &[selection.head, selection.anchor],
            window,
        );
        let head_at = layout.position_for_index(selection.head);
        let caret_height = layout.line_height_at(selection.head);
        let images = editor.images.clone();
        // the images on and near the screen
        let near = (visible.1 - visible.0).max(px(200.0));
        let wanted: Vec<String> = layout
            .lines
            .iter()
            .filter(|l| l.y + l.height >= visible.0 - near && l.y <= visible.1 + near)
            .filter_map(|l| l.display.as_deref()?.block.image.as_ref())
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
                let vis_start = layout.lines[first_vis].start;
                let vis_end = layout.lines[last_vis].start + layout.lines[last_vis].len;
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
                        if b.bottom() >= clip.top() && b.top() <= clip.bottom() {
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
            .filter(|b| b.bottom() >= clip.top() && b.top() <= clip.bottom())
            .map(|b| fill(b, palette.selection))
            .collect();
        let caret = selection.is_empty().then(|| {
            fill(
                Bounds::new(origin + head_at, size(px(2.0), caret_height)),
                palette.caret,
            )
        });
        let metrics = setup.block_metrics();
        // start loading images (the editor is not borrowed any more)
        if load_images(&images, wanted, window, cx) {
            window.refresh();
        }
        Prepaint {
            layout,
            search_matches: match_quads,
            selection: selection_quads,
            caret,
            scroll_y,
            metrics,
            palette,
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
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
            if phase == DispatchPhase::Bubble {
                editor.update(cx, |e, cx| e.on_mouse_move(event, cx));
            }
        });
        let editor = self.editor.clone();
        window.on_mouse_event(move |_: &gpui::MouseUpEvent, phase, _, cx| {
            if phase == DispatchPhase::Bubble {
                editor.update(cx, |e, _| e.drag = None);
            }
        });

        let focused = focus.is_focused(window);
        let visible = window.content_mask().bounds;
        let (metrics, palette) = (prepaint.metrics, prepaint.palette);
        let on_screen = |line: &LineLayout| {
            let top = bounds.origin.y + line.y;
            !(top + line.height < visible.top() || top > visible.bottom())
        };
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            // code block backgrounds: one rounded box per run of code lines
            let mut run: Option<(Pixels, Pixels)> = None;
            let mut boxes: Vec<(Pixels, Pixels)> = Vec::new();
            for line in &prepaint.layout.lines {
                if line.code != CodeLine::None {
                    let (top, bottom) = (
                        bounds.origin.y + line.y,
                        bounds.origin.y + line.y + line.height,
                    );
                    run = Some(run.map_or((top, bottom), |(t, _)| (t, bottom)));
                } else if let Some(r) = run.take() {
                    boxes.push(r);
                }
            }
            boxes.extend(run);
            for (top, bottom) in boxes {
                // the margin above and below the block is part of its lines' height
                let (top, bottom) = (top + metrics.code_margin, bottom - metrics.code_margin);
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
            }
            // quote bars and rules
            for line in prepaint.layout.lines.iter().filter(|l| on_screen(l)) {
                let top = bounds.origin.y + line.y;
                for depth in 0..line.quote {
                    let x = bounds.origin.x
                        + metrics.quote_indent * f32::from(depth)
                        + metrics.quote_indent * 0.25;
                    window.paint_quad(fill(
                        Bounds::new(point(x, top), size(metrics.quote_bar_width, line.height)),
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
            // tables: header shading, borders and the cells
            for (i, line) in prepaint.layout.lines.iter().enumerate() {
                let Some(table) = &line.table else { continue };
                if table.delimiter || !on_screen(line) {
                    continue;
                }
                let top = bounds.origin.y + line.y;
                let total = table.columns.iter().fold(Pixels::ZERO, |a, w| a + *w);
                if table.header {
                    window.paint_quad(fill(
                        Bounds::new(point(bounds.origin.x, top), size(total, line.height)),
                        palette.table_header_background,
                    ));
                }
                let border = |window: &mut Window, b: Bounds<Pixels>| {
                    window.paint_quad(fill(b, palette.table_border));
                };
                let first_row = i == 0 || prepaint.layout.lines[i - 1].table.is_none();
                if first_row {
                    border(
                        window,
                        Bounds::new(point(bounds.origin.x, top), size(total, px(1.0))),
                    );
                }
                border(
                    window,
                    Bounds::new(
                        point(bounds.origin.x, top + line.height - px(1.0)),
                        size(total, px(1.0)),
                    ),
                );
                let mut x = bounds.origin.x;
                for width in std::iter::once(&Pixels::ZERO).chain(table.columns.iter()) {
                    x += *width;
                    // the last line is drawn inside the table, not on the edge the editor clips
                    let at = if x >= bounds.origin.x + total - px(0.5) {
                        x - px(1.0)
                    } else {
                        x
                    };
                    border(
                        window,
                        Bounds::new(point(at, top), size(px(1.0), line.height)),
                    );
                }
                for cell in &line.cells {
                    cell.shaped
                        .paint(
                            point(bounds.origin.x + cell.x, top + line.pad_top),
                            line.line_height,
                            TextAlign::Left,
                            None,
                            window,
                            cx,
                        )
                        .ok();
                }
            }
            for quad in prepaint.search_matches.drain(..) {
                window.paint_quad(quad);
            }
            for quad in prepaint.selection.drain(..) {
                window.paint_quad(quad);
            }
            // pictures
            for line in prepaint.layout.lines.iter().filter(|l| on_screen(l)) {
                if let Some(slot) = &line.image {
                    let top = bounds.origin.y + line.y + line.pad_top;
                    let image_bounds = Bounds::new(
                        point(bounds.origin.x + line.x, top),
                        size(slot.width, slot.height),
                    );
                    window
                        .paint_image(
                            image_bounds,
                            image_bounds,
                            Corners::all(px(4.0)),
                            slot.data.clone(),
                            0,
                            false,
                        )
                        .ok();
                }
            }
            // text and list gutters
            for line in prepaint.layout.lines.iter().filter(|l| on_screen(l)) {
                let top = bounds.origin.y + line.y + line.pad_top;
                if let Some(shaped) = &line.shaped {
                    let at = point(bounds.origin.x + line.x, top);
                    shaped
                        .paint(at, line.line_height, TextAlign::Left, None, window, cx)
                        .ok();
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
                        paint_checkbox(
                            window,
                            point(bounds.origin.x + line.x + a.x, top + a.y),
                            b.x - a.x,
                            line.line_height,
                            run.style.checkbox == Some(true),
                            &prepaint.palette,
                        );
                    }
                }
            }
            if focused {
                let (visible, blinking, pending) = {
                    let editor = self.editor.read(cx);
                    let (visible, blinking) = editor.caret_phase(cx);
                    (visible, blinking, editor.blink_pending.clone())
                };
                if let Some(caret) = prepaint.caret.take()
                    && visible
                {
                    window.paint_quad(caret);
                }
                // a blinking caret needs a repaint for its next phase
                if blinking && !pending.get() {
                    pending.set(true);
                    window
                        .spawn(cx, async move |cx| {
                            cx.background_executor()
                                .timer(std::time::Duration::from_millis(250))
                                .await;
                            pending.set(false);
                            cx.update(|window, _| window.refresh()).ok();
                        })
                        .detach();
                }
            }
        });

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
