//! Mouse, wheel, keyboard, and floating-text interaction state machine for [`CanvasView`].

use std::f32::consts::FRAC_PI_4;

use diana_core::canvas::{
    AlignOp, ArrowHead, CARD_MIN_HEIGHT, CARD_MIN_WIDTH, CanvasColor, CanvasElement,
    ConnectorBinding, ConnectorSnap, CornerRadius, DEFAULT_FONT_SIZE, DEFAULT_TEXT_CARD_SIZE,
    DistributeOp, ElementKind, ElementStyle, FillStyle, GRID_STEP, MAX_IMAGE_BASE64_BYTES, RectF,
    ResizeHandle, SHAPE_LABEL_FONT_SIZE, StrokeStyle, StrokeWidth, TextAlign, Vec2, align_elements,
    bring_to_front, compute_smart_guides, detach_bindings_for_deleted, distribute_elements,
    duplicate_elements, element_bounds, elements_in_rect, encode_base64,
    expand_selection_with_groups, group_elements, hit_test, hit_test_handle, paste_elements,
    resize_element_from, resize_rect, send_to_back, simplify_freehand, snap_connector_to_shapes,
    snap_point, snap_rect, translate_element, ungroup_elements, update_bound_connectors,
};
use gpui::{
    AppContext as _, ClipboardEntry, Context, ExternalPaths, Image, ImageFormat, KeyDownEvent,
    KeyUpEvent, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ScrollDelta, ScrollEvent, Window,
};
use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use image::{ColorType, ImageEncoder as _, codecs::png::PngEncoder};

use crate::i18n::tr;

use super::{
    CanvasEvent, CanvasHostMode, CanvasTool, CanvasView, CardEditState, ConnectorEndpoint,
    DragState, MAX_ZOOM, MIN_ZOOM, SELECTION_PAD_PX, TextEditState, TextEditTarget,
};

/// Minimum screen-pixel movement before recording a new freehand sample point.
const FREEHAND_MIN_SCREEN_STEP_PX: f32 = 2.5;
/// Maximum trail points rendered during an active eraser sweep.
const ERASER_TRAIL_MAX_POINTS: usize = 24;
/// Screen-pixel snap radius for shape vertices and edge midpoints when placing connector endpoints.
const CONNECTOR_VERTEX_SNAP_PX: f32 = 14.0;
/// Screen-pixel snap radius for continuous shape edges when placing connector endpoints.
const CONNECTOR_EDGE_SNAP_PX: f32 = 12.0;
/// Screen-pixel snap radius for hovering shape vertices/midpoints in Select mode to start a connector.
const SELECT_EDGE_VERTEX_SNAP_PX: f32 = 10.0;
/// Screen-pixel snap radius for hovering continuous shape edges in Select mode to start a connector.
const SELECT_EDGE_SNAP_PX: f32 = 7.5;
/// Screen-pixel snap threshold for smart alignment guides during drag movement.
const SMART_GUIDE_SNAP_PX: f32 = 6.0;
/// Maximum initial world dimension (px) for pasted or dropped annotation screenshots.
const MAX_INSERTED_IMAGE_DIM: f32 = 640.0;

impl CanvasView {
    /// Snaps `world` to the 20 px canvas grid when grid snapping is enabled and `Alt` is not held.
    pub(crate) fn maybe_snap_grid(&self, world: Vec2, alt_bypass: bool) -> Vec2 {
        if self.snap_to_grid && !alt_bypass {
            snap_point(world, GRID_STEP)
        } else {
            world
        }
    }

    /// Resolves a connector endpoint: prioritizes shape vertices/edges over grid snapping.
    /// Holding `Alt` temporarily disables both shape and grid snapping.
    pub(crate) fn resolve_connector_point(
        &self,
        raw_world: Vec2,
        exclude_id: Option<u64>,
        alt_bypass: bool,
    ) -> (Vec2, Option<ConnectorSnap>) {
        if !alt_bypass {
            if let Some(snap) = snap_connector_to_shapes(
                &self.doc,
                raw_world,
                exclude_id,
                CONNECTOR_VERTEX_SNAP_PX / self.zoom,
                CONNECTOR_EDGE_SNAP_PX / self.zoom,
            ) {
                return (snap.point, Some(snap));
            }
            if self.snap_to_grid {
                return (snap_point(raw_world, GRID_STEP), None);
            }
        }
        (raw_world, None)
    }

    /// Detects a magnetic edge/anchor point on a connectable shape while in Select mode so the
    /// user can drag directly from any shape edge to create a bound connector.
    pub(crate) fn select_edge_snap(&self, world: Vec2, alt: bool) -> Option<ConnectorSnap> {
        if self.tool != CanvasTool::Select || self.space_held || alt {
            return None;
        }
        let snap = snap_connector_to_shapes(
            &self.doc,
            world,
            None,
            SELECT_EDGE_VERTEX_SNAP_PX / self.zoom,
            SELECT_EDGE_SNAP_PX / self.zoom,
        )?;
        // Keep a NoteCard's top-right jump icon ("↗") clickable instead of starting a connector.
        if let Some(el) = self.doc.get(snap.binding.element_id)
            && let ElementKind::NoteCard { origin, size, .. } = &el.kind
        {
            let r = RectF::new(origin.x, origin.y, size.x, size.y).normalized();
            if world.x >= r.right() - 32.0
                && world.x <= r.right()
                && world.y >= r.top()
                && world.y <= r.top() + 34.0
            {
                return None;
            }
        }
        Some(snap)
    }

    /// Builds the transient preview element for an in-progress creation gesture, if any.
    pub(crate) fn active_preview_element(&self) -> Option<CanvasElement> {
        let preview_id = self.doc.next_id();
        match &self.drag {
            Some(DragState::CreateFreehand {
                points,
                highlighter,
                ..
            }) if !points.is_empty() => Some(CanvasElement::new(
                preview_id,
                if *highlighter {
                    ElementKind::Highlighter {
                        points: points.clone(),
                    }
                } else {
                    ElementKind::Freehand {
                        points: points.clone(),
                    }
                },
                self.current_style.clone(),
            )),
            Some(DragState::CreateShape {
                tool,
                start_world,
                current_world,
                start_binding,
                end_binding,
                shift,
            }) => {
                let kind = self.shape_kind_from_drag(
                    *tool,
                    *start_world,
                    *current_world,
                    *start_binding,
                    *end_binding,
                    *shift,
                )?;
                Some(CanvasElement::new(
                    preview_id,
                    kind,
                    self.current_style.clone(),
                ))
            }
            _ => None,
        }
    }

    fn shape_kind_from_drag(
        &self,
        tool: CanvasTool,
        start: Vec2,
        current: Vec2,
        start_binding: Option<ConnectorBinding>,
        end_binding: Option<ConnectorBinding>,
        shift: bool,
    ) -> Option<ElementKind> {
        match tool {
            CanvasTool::Rect | CanvasTool::Ellipse | CanvasTool::Diamond => {
                let end = if shift {
                    constrain_square(start, current)
                } else {
                    current
                };
                let mut r = RectF::from_points(start, end);
                if self.snap_to_grid && (r.w > 0.0 || r.h > 0.0) {
                    r = snap_rect(r, GRID_STEP, GRID_STEP);
                }
                let origin = Vec2::new(r.x, r.y);
                let size = Vec2::new(r.w, r.h);
                match tool {
                    CanvasTool::Rect => Some(ElementKind::Rect {
                        origin,
                        size,
                        radius: self.current_radius,
                    }),
                    CanvasTool::Ellipse => Some(ElementKind::Ellipse { origin, size }),
                    CanvasTool::Diamond => Some(ElementKind::Diamond { origin, size }),
                    _ => None,
                }
            }
            CanvasTool::Line => {
                let end = if shift && end_binding.is_none() {
                    constrain_angle_45(start, current)
                } else {
                    current
                };
                Some(ElementKind::Connector {
                    start,
                    end,
                    start_head: ArrowHead::None,
                    end_head: ArrowHead::None,
                    start_binding,
                    end_binding,
                })
            }
            CanvasTool::Arrow => {
                let end = if shift && end_binding.is_none() {
                    constrain_angle_45(start, current)
                } else {
                    current
                };
                let end_head = if self.current_start_head == ArrowHead::None
                    && self.current_end_head == ArrowHead::None
                {
                    ArrowHead::OpenV
                } else {
                    self.current_end_head
                };
                Some(ElementKind::Connector {
                    start,
                    end,
                    start_head: self.current_start_head,
                    end_head,
                    start_binding,
                    end_binding,
                })
            }
            _ => None,
        }
    }

    pub(crate) fn on_left_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.confirm_close {
            return;
        }
        self.focus.focus(window, cx);
        if self.style_popover_open {
            self.style_popover_open = false;
        }
        if self.context_menu_pos.is_some() {
            self.context_menu_pos = None;
        }
        if self.note_picker_open {
            self.close_note_picker(cx);
        }
        if self.text_edit.is_some() {
            self.commit_text_edit(cx);
        }
        if self.card_edit.is_some() {
            self.commit_card_edit(cx);
        }

        let Some(bounds) = self.canvas_bounds.get() else {
            return;
        };
        let world = self.screen_to_canvas(bounds, event.position);

        // Space + drag or Hand tool always pans.
        if self.space_held || self.tool == CanvasTool::Hand {
            self.drag = Some(DragState::Pan {
                start_screen: event.position,
                start_pan: self.pan,
            });
            cx.notify();
            return;
        }

        match self.tool {
            CanvasTool::Select => self.handle_select_mouse_down(event, world, window, cx),
            CanvasTool::Hand => {
                self.drag = Some(DragState::Pan {
                    start_screen: event.position,
                    start_pan: self.pan,
                });
                cx.notify();
            }
            CanvasTool::Pen | CanvasTool::Highlighter => {
                self.selected.clear();
                self.drag = Some(DragState::CreateFreehand {
                    points: vec![world],
                    last_screen: event.position,
                    highlighter: self.tool == CanvasTool::Highlighter,
                });
                cx.notify();
            }
            CanvasTool::Rect | CanvasTool::Ellipse | CanvasTool::Diamond => {
                self.selected.clear();
                self.snap_preview = None;
                let snapped = self.maybe_snap_grid(world, event.modifiers.alt);
                self.drag = Some(DragState::CreateShape {
                    tool: self.tool,
                    start_world: snapped,
                    current_world: snapped,
                    start_binding: None,
                    end_binding: None,
                    shift: event.modifiers.shift,
                });
                cx.notify();
            }
            CanvasTool::Line | CanvasTool::Arrow => {
                self.selected.clear();
                let (start_pt, start_snap) =
                    self.resolve_connector_point(world, None, event.modifiers.alt);
                self.snap_preview = start_snap;
                self.drag = Some(DragState::CreateShape {
                    tool: self.tool,
                    start_world: start_pt,
                    current_world: start_pt,
                    start_binding: start_snap.map(|s| s.binding),
                    end_binding: None,
                    shift: event.modifiers.shift,
                });
                cx.notify();
            }
            CanvasTool::Text => {
                // Clicking an existing text element re-edits it; otherwise places new text.
                let tol = 6.0 / self.zoom;
                if let Some(hit_id) = hit_test(&self.doc, world, tol)
                    && let Some(el) = self.doc.get(hit_id)
                    && matches!(el.kind, ElementKind::Text { .. })
                {
                    self.selected = vec![hit_id];
                    self.open_text_editor_for_existing(hit_id, window, cx);
                    return;
                }
                self.selected.clear();
                let snapped = self.maybe_snap_grid(world, event.modifiers.alt);
                self.open_text_editor_new(snapped, window, cx);
            }
            CanvasTool::TextCard => {
                let size = DEFAULT_TEXT_CARD_SIZE;
                let raw_origin = Vec2::new(world.x - size.x * 0.5, world.y - size.y * 0.5);
                let origin = self.maybe_snap_grid(raw_origin, event.modifiers.alt);
                self.history.push(self.doc.clone());
                let id = self.doc.push(
                    ElementKind::TextCard {
                        origin,
                        size,
                        title: String::new(),
                        body: String::new(),
                    },
                    ElementStyle {
                        stroke: self.current_style.stroke.clone(),
                        fill: FillStyle::Card,
                        ..ElementStyle::default()
                    },
                );
                self.selected = vec![id];
                self.tool = CanvasTool::Select;
                self.sync_change_notification(cx);
                self.open_card_editor(id, window, cx);
            }
            CanvasTool::Eraser => {
                self.selected.clear();
                let mut snapshot_taken = false;
                self.erase_at(world, &mut snapshot_taken);
                self.drag = Some(DragState::Erase {
                    snapshot_taken,
                    trail: vec![world],
                });
                cx.notify();
            }
        }
    }

    fn handle_select_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        world: Vec2,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // 1a. If a single Connector is selected, check its start/end endpoint handles first.
        if let Some((conn_id, start, end)) = self.selected_single_connector() {
            let handle_radius = 10.0 / self.zoom;
            let hit_endpoint = if world.distance(end) <= handle_radius {
                Some(ConnectorEndpoint::End)
            } else if world.distance(start) <= handle_radius {
                Some(ConnectorEndpoint::Start)
            } else {
                None
            };
            if let Some(endpoint) = hit_endpoint {
                self.drag = Some(DragState::DragConnectorEndpoint {
                    element_id: conn_id,
                    endpoint,
                    moved: false,
                });
                cx.notify();
                return;
            }
        }

        // 1b. Check 8 resize handles on current selection frame.
        if self.selected_single_connector().is_none()
            && let Some(frame) = self.selection_frame_world()
            && let Some(initial_bounds) = self.selection_bounds()
        {
            let handle_radius = 9.0 / self.zoom;
            if let Some(handle) = hit_test_handle(frame, world, handle_radius) {
                let originals: Vec<CanvasElement> = self
                    .selected
                    .iter()
                    .filter_map(|id| self.doc.get(*id).cloned())
                    .collect();
                if !originals.is_empty() {
                    self.drag = Some(DragState::Resize {
                        handle,
                        initial_bounds,
                        originals,
                        moved: false,
                    });
                    cx.notify();
                    return;
                }
            }
        }

        // 1c. Hovering a shape edge or anchor point in Select mode starts a quick connector drag.
        if event.click_count == 1
            && !event.modifiers.shift
            && !event.modifiers.alt
            && let Some(snap) = self.select_edge_snap(world, false)
        {
            self.snap_preview = Some(snap);
            self.drag = Some(DragState::CreateShape {
                tool: CanvasTool::Arrow,
                start_world: snap.point,
                current_world: snap.point,
                start_binding: Some(snap.binding),
                end_binding: None,
                shift: event.modifiers.shift,
            });
            cx.notify();
            return;
        }

        // 2. Hit test elements from top to bottom.
        let tol = 6.0 / self.zoom;
        if let Some(hit_id) = hit_test(&self.doc, world, tol) {
            // Single click on top-right jump icon ("↗") of a NoteCard opens that note directly.
            if event.click_count == 1
                && let Some(el) = self.doc.get(hit_id)
                && let ElementKind::NoteCard {
                    origin,
                    size,
                    note_path,
                    ..
                } = &el.kind
            {
                let r = RectF::new(origin.x, origin.y, size.x, size.y).normalized();
                if world.x >= r.right() - 32.0
                    && world.x <= r.right()
                    && world.y >= r.top()
                    && world.y <= r.top() + 34.0
                    && let Some(abs) = self.resolve_note_card_path(note_path)
                {
                    cx.emit(CanvasEvent::OpenNote(abs));
                    return;
                }
            }

            // Double-click Text, fillable shape, TextCard, or NoteCard.
            if event.click_count >= 2
                && let Some(el) = self.doc.get(hit_id)
            {
                if matches!(el.kind, ElementKind::Text { .. }) {
                    self.selected = vec![hit_id];
                    self.sync_style_from_selection();
                    self.open_text_editor_for_existing(hit_id, window, cx);
                    return;
                }
                if el.kind.is_fillable() {
                    self.selected = vec![hit_id];
                    self.sync_style_from_selection();
                    self.open_shape_label_editor(hit_id, window, cx);
                    return;
                }
                if matches!(el.kind, ElementKind::TextCard { .. }) {
                    self.selected = vec![hit_id];
                    self.sync_style_from_selection();
                    self.open_card_editor(hit_id, window, cx);
                    return;
                }
                if let ElementKind::NoteCard { note_path, .. } = &el.kind
                    && let Some(abs) = self.resolve_note_card_path(note_path)
                {
                    cx.emit(CanvasEvent::OpenNote(abs));
                    return;
                }
            }

            let group_ids = expand_selection_with_groups(&self.doc, &[hit_id]);
            if event.modifiers.shift {
                let all_selected = group_ids.iter().all(|id| self.selected.contains(id));
                if all_selected {
                    self.selected.retain(|id| !group_ids.contains(id));
                } else {
                    for id in group_ids {
                        if !self.selected.contains(&id) {
                            self.selected.push(id);
                        }
                    }
                }
                self.sync_style_from_selection();
                cx.notify();
                return;
            }

            if !self.selected.contains(&hit_id) {
                self.selected = group_ids;
            }
            self.sync_style_from_selection();
            let originals: Vec<CanvasElement> = self
                .selected
                .iter()
                .filter_map(|id| self.doc.get(*id).cloned())
                .collect();
            let initial_bounds = self
                .selection_bounds()
                .unwrap_or_else(|| RectF::new(world.x, world.y, 0.0, 0.0));
            self.drag = Some(DragState::Move {
                start_world: world,
                initial_bounds,
                originals,
                moved: false,
            });
            cx.notify();
            return;
        }

        // 3. Blank canvas click: begin marquee selection.
        let base_selection = if event.modifiers.shift {
            self.selected.clone()
        } else {
            self.selected.clear();
            Vec::new()
        };
        self.drag = Some(DragState::Marquee {
            start_world: world,
            current_world: world,
            additive: event.modifiers.shift,
            base_selection,
        });
        self.sync_change_notification(cx);
        cx.notify();
    }

    pub(crate) fn on_middle_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.confirm_close {
            return;
        }
        self.focus.focus(window, cx);
        self.context_menu_pos = None;
        self.drag = Some(DragState::Pan {
            start_screen: event.position,
            start_pan: self.pan,
        });
        self.sync_change_notification(cx);
        cx.notify();
    }

    pub(crate) fn on_right_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.confirm_close {
            return;
        }
        self.focus.focus(window, cx);
        if self.style_popover_open {
            self.style_popover_open = false;
        }
        if self.note_picker_open {
            self.close_note_picker(cx);
        }
        if self.text_edit.is_some() {
            self.commit_text_edit(cx);
        }
        if self.card_edit.is_some() {
            self.commit_card_edit(cx);
        }
        let Some(bounds) = self.canvas_bounds.get() else {
            return;
        };
        let world = self.screen_to_canvas(bounds, event.position);
        let tol = 6.0 / self.zoom;
        if let Some(hit_id) = hit_test(&self.doc, world, tol) {
            if !self.selected.contains(&hit_id) {
                self.selected = expand_selection_with_groups(&self.doc, &[hit_id]);
                self.sync_style_from_selection();
            }
            self.context_menu_pos = Some(event.position - bounds.origin);
        } else {
            self.context_menu_pos = None;
        }
        cx.notify();
    }

    pub(crate) fn on_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(bounds) = self.canvas_bounds.get() else {
            return;
        };
        let world = self.screen_to_canvas(bounds, event.position);

        if self.drag.is_none() {
            // Update hover cursor over connector endpoints or selection resize handles, and show
            // magnetic shape snap preview when hovering with Line / Arrow tools.
            let mut changed = false;
            let next_endpoint = if self.tool == CanvasTool::Select && !self.space_held {
                self.selected_single_connector().and_then(|(_, s, e)| {
                    let r = 10.0 / self.zoom;
                    if world.distance(e) <= r {
                        Some(ConnectorEndpoint::End)
                    } else if world.distance(s) <= r {
                        Some(ConnectorEndpoint::Start)
                    } else {
                        None
                    }
                })
            } else {
                None
            };
            if next_endpoint != self.hovered_connector_endpoint {
                self.hovered_connector_endpoint = next_endpoint;
                changed = true;
            }
            let next_handle = if self.tool == CanvasTool::Select
                && !self.space_held
                && self.selected_single_connector().is_none()
            {
                self.selection_frame_world()
                    .and_then(|frame| hit_test_handle(frame, world, 9.0 / self.zoom))
            } else {
                None
            };
            if next_handle != self.hovered_handle {
                self.hovered_handle = next_handle;
                changed = true;
            }
            let next_snap = if matches!(self.tool, CanvasTool::Line | CanvasTool::Arrow)
                && !self.space_held
                && !event.modifiers.alt
            {
                snap_connector_to_shapes(
                    &self.doc,
                    world,
                    None,
                    CONNECTOR_VERTEX_SNAP_PX / self.zoom,
                    CONNECTOR_EDGE_SNAP_PX / self.zoom,
                )
            } else if self.tool == CanvasTool::Select
                && next_endpoint.is_none()
                && next_handle.is_none()
            {
                self.select_edge_snap(world, event.modifiers.alt)
            } else {
                None
            };
            if next_snap != self.snap_preview {
                self.snap_preview = next_snap;
                changed = true;
            }
            if changed {
                cx.notify();
            }
            return;
        }

        let Some(mut drag) = self.drag.take() else {
            return;
        };

        match &mut drag {
            DragState::Pan {
                start_screen,
                start_pan,
            } => {
                self.pan = (
                    start_pan.0 + f32::from(event.position.x - start_screen.x),
                    start_pan.1 + f32::from(event.position.y - start_screen.y),
                );
            }
            DragState::Move {
                start_world,
                initial_bounds,
                originals,
                moved,
            } => {
                let raw_delta = world - *start_world;
                if !*moved && raw_delta.length() * self.zoom >= 1.5 {
                    self.history.push(self.doc.clone());
                    *moved = true;
                }
                if *moved {
                    let moved_ids: Vec<u64> = originals.iter().map(|o| o.id).collect();
                    let has_grid_subject = originals.iter().any(|o| {
                        !matches!(
                            o.kind,
                            ElementKind::Freehand { .. } | ElementKind::Highlighter { .. }
                        )
                    });
                    let mut delta = raw_delta;
                    if !event.modifiers.alt {
                        let raw_rect = RectF::new(
                            initial_bounds.x + raw_delta.x,
                            initial_bounds.y + raw_delta.y,
                            initial_bounds.w,
                            initial_bounds.h,
                        );
                        let guide_snap = compute_smart_guides(
                            &self.doc,
                            raw_rect,
                            &moved_ids,
                            SMART_GUIDE_SNAP_PX / self.zoom,
                        );
                        let grid_origin = snap_point(
                            Vec2::new(initial_bounds.x, initial_bounds.y) + raw_delta,
                            GRID_STEP,
                        );
                        let grid_delta =
                            grid_origin - Vec2::new(initial_bounds.x, initial_bounds.y);
                        delta.x = if guide_snap.snapped_x {
                            raw_delta.x + guide_snap.delta.x
                        } else if self.snap_to_grid && has_grid_subject {
                            grid_delta.x
                        } else {
                            raw_delta.x
                        };
                        delta.y = if guide_snap.snapped_y {
                            raw_delta.y + guide_snap.delta.y
                        } else if self.snap_to_grid && has_grid_subject {
                            grid_delta.y
                        } else {
                            raw_delta.y
                        };
                        self.smart_guides = guide_snap.guides;
                    } else {
                        self.smart_guides.clear();
                    }

                    for orig in originals.iter() {
                        if let Some(el) = self.doc.get_mut(orig.id) {
                            *el = orig.clone();
                            translate_element(el, delta.x, delta.y);
                            // If a connector is dragged independently of a bound target, detach it.
                            if let ElementKind::Connector {
                                start_binding,
                                end_binding,
                                ..
                            } = &mut el.kind
                            {
                                if start_binding.is_some_and(|b| !moved_ids.contains(&b.element_id))
                                {
                                    *start_binding = None;
                                }
                                if end_binding.is_some_and(|b| !moved_ids.contains(&b.element_id)) {
                                    *end_binding = None;
                                }
                            }
                        }
                    }
                    update_bound_connectors(&mut self.doc, &moved_ids);
                }
            }
            DragState::Resize {
                handle,
                initial_bounds,
                originals,
                moved,
            } => {
                let pad = SELECTION_PAD_PX / self.zoom;
                let raw_target = world - handle_pad_offset(*handle, pad);
                let has_grid_subject = originals
                    .iter()
                    .any(|o| !matches!(o.kind, ElementKind::Freehand { .. }));
                let snap_grid = self.snap_to_grid && !event.modifiers.alt && has_grid_subject;
                let target = if snap_grid {
                    snap_point(raw_target, GRID_STEP)
                } else {
                    raw_target
                };
                if !*moved {
                    self.history.push(self.doc.clone());
                    *moved = true;
                }
                let keep_aspect = event.modifiers.shift;
                let resized_ids: Vec<u64> = originals.iter().map(|o| o.id).collect();
                if originals.len() == 1 {
                    let orig = &originals[0];
                    if let Some(el) = self.doc.get_mut(orig.id) {
                        let mut resized = resize_element_from(orig, *handle, target, keep_aspect);
                        if snap_grid {
                            snap_resized_shape_to_grid(&mut resized);
                        }
                        *el = resized;
                    }
                } else {
                    let mut new_bounds = resize_rect(*initial_bounds, *handle, target, keep_aspect);
                    if snap_grid {
                        new_bounds = snap_rect(new_bounds, GRID_STEP, GRID_STEP);
                    }
                    for orig in originals.iter() {
                        if let Some(el) = self.doc.get_mut(orig.id) {
                            *el = remap_element_between_rects(orig, *initial_bounds, new_bounds);
                        }
                    }
                }
                update_bound_connectors(&mut self.doc, &resized_ids);
            }
            DragState::DragConnectorEndpoint {
                element_id,
                endpoint,
                moved,
            } => {
                if !*moved {
                    self.history.push(self.doc.clone());
                    *moved = true;
                }
                let (pt, snap) =
                    self.resolve_connector_point(world, Some(*element_id), event.modifiers.alt);
                self.snap_preview = snap;
                let binding = snap.map(|s| s.binding);
                if let Some(el) = self.doc.get_mut(*element_id)
                    && let ElementKind::Connector {
                        start,
                        end,
                        start_binding,
                        end_binding,
                        ..
                    } = &mut el.kind
                {
                    let final_pt = if event.modifiers.shift && binding.is_none() {
                        let anchor = match *endpoint {
                            ConnectorEndpoint::Start => *end,
                            ConnectorEndpoint::End => *start,
                        };
                        constrain_angle_45(anchor, pt)
                    } else {
                        pt
                    };
                    match *endpoint {
                        ConnectorEndpoint::Start => {
                            *start = final_pt;
                            *start_binding = binding;
                        }
                        ConnectorEndpoint::End => {
                            *end = final_pt;
                            *end_binding = binding;
                        }
                    }
                }
            }
            DragState::Marquee {
                start_world,
                current_world,
                additive,
                base_selection,
            } => {
                *current_world = world;
                let rect = RectF::from_points(*start_world, *current_world);
                let hits = elements_in_rect(&self.doc, rect);
                let mut next = if *additive {
                    base_selection.clone()
                } else {
                    Vec::new()
                };
                for id in hits {
                    if !next.contains(&id) {
                        next.push(id);
                    }
                }
                self.selected = next;
            }
            DragState::CreateFreehand {
                points,
                last_screen,
                ..
            } => {
                let dx = f32::from(event.position.x - last_screen.x);
                let dy = f32::from(event.position.y - last_screen.y);
                if dx * dx + dy * dy >= FREEHAND_MIN_SCREEN_STEP_PX * FREEHAND_MIN_SCREEN_STEP_PX {
                    points.push(world);
                    *last_screen = event.position;
                }
            }
            DragState::CreateShape {
                tool,
                current_world,
                end_binding,
                shift,
                ..
            } => {
                *shift = event.modifiers.shift;
                if matches!(*tool, CanvasTool::Line | CanvasTool::Arrow) {
                    let (pt, snap) = self.resolve_connector_point(world, None, event.modifiers.alt);
                    *current_world = pt;
                    *end_binding = snap.map(|s| s.binding);
                    self.snap_preview = snap;
                } else {
                    *current_world = self.maybe_snap_grid(world, event.modifiers.alt);
                    *end_binding = None;
                    self.snap_preview = None;
                }
            }
            DragState::Erase {
                snapshot_taken,
                trail,
            } => {
                if let Some(&prev) = trail.last() {
                    // Interpolate along fast sweeps so thin strokes are never skipped.
                    let dist = prev.distance(world);
                    let step = (6.0 / self.zoom).max(2.0);
                    let steps = ((dist / step).ceil() as usize).clamp(1, 24);
                    for i in 1..=steps {
                        let p = prev.lerp(world, i as f32 / steps as f32);
                        self.erase_at(p, snapshot_taken);
                    }
                } else {
                    self.erase_at(world, snapshot_taken);
                }
                trail.push(world);
                if trail.len() > ERASER_TRAIL_MAX_POINTS {
                    let excess = trail.len() - ERASER_TRAIL_MAX_POINTS;
                    trail.drain(0..excess);
                }
            }
        }

        self.drag = Some(drag);
        self.sync_change_notification(cx);
        cx.notify();
    }

    pub(crate) fn on_mouse_up(
        &mut self,
        _event: &MouseUpEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(drag) = self.drag.take() else {
            return;
        };

        match drag {
            DragState::CreateFreehand {
                points,
                highlighter,
                ..
            } => {
                if !points.is_empty() {
                    let eps = (1.2 / self.zoom).clamp(0.4, 2.5);
                    let simplified = simplify_freehand(&points, eps);
                    self.history.push(self.doc.clone());
                    let kind = if highlighter {
                        ElementKind::Highlighter { points: simplified }
                    } else {
                        ElementKind::Freehand { points: simplified }
                    };
                    self.doc.push(kind, self.current_style.clone());
                }
            }
            DragState::CreateShape {
                tool,
                start_world,
                current_world,
                start_binding,
                end_binding,
                shift,
            } => {
                self.snap_preview = None;
                let min_drag = 2.5 / self.zoom;
                if start_world.distance(current_world) >= min_drag
                    && let Some(kind) = self.shape_kind_from_drag(
                        tool,
                        start_world,
                        current_world,
                        start_binding,
                        end_binding,
                        shift,
                    )
                {
                    self.history.push(self.doc.clone());
                    let id = self.doc.push(kind, self.current_style.clone());
                    if self.tool == CanvasTool::Select {
                        self.selected = vec![id];
                        self.sync_style_from_selection();
                    }
                } else if self.tool == CanvasTool::Select
                    && let Some(binding) = start_binding
                {
                    self.selected = expand_selection_with_groups(&self.doc, &[binding.element_id]);
                    self.sync_style_from_selection();
                }
            }
            DragState::DragConnectorEndpoint { .. } => {
                self.snap_preview = None;
            }
            DragState::Marquee { .. } => {
                self.selected = expand_selection_with_groups(&self.doc, &self.selected);
                self.sync_style_from_selection();
            }
            DragState::Move { .. } => {
                self.smart_guides.clear();
            }
            DragState::Pan { .. } | DragState::Resize { .. } | DragState::Erase { .. } => {}
        }

        self.sync_change_notification(cx);
        cx.notify();
    }

    pub(crate) fn on_scroll_wheel(
        &mut self,
        event: &ScrollEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.confirm_close {
            return;
        }
        if self.context_menu_pos.is_some() {
            self.context_menu_pos = None;
        }
        let (dx, dy) = match event.delta {
            ScrollDelta::Lines(p) => (p.x * 28.0, p.y * 28.0),
            ScrollDelta::Pixels(p) => (f32::from(p.x), f32::from(p.y)),
        };

        if event.modifiers.control || event.modifiers.platform {
            if dy.abs() < 0.01 {
                return;
            }
            let factor = if dy > 0.0 { 1.1 } else { 1.0 / 1.1 };
            let old_zoom = self.zoom;
            let new_zoom = (old_zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
            if (new_zoom - old_zoom).abs() < 0.001 {
                return;
            }
            // Zoom anchored on the cursor position.
            if let Some(bounds) = self.canvas_bounds.get() {
                let cx_off = f32::from(event.position.x - bounds.origin.x)
                    - f32::from(bounds.size.width) * 0.5;
                let cy_off = f32::from(event.position.y - bounds.origin.y)
                    - f32::from(bounds.size.height) * 0.5;
                let ratio = new_zoom / old_zoom;
                self.pan.0 = cx_off - (cx_off - self.pan.0) * ratio;
                self.pan.1 = cy_off - (cy_off - self.pan.1) * ratio;
            }
            self.zoom = new_zoom;
            cx.notify();
        } else if dx.abs() > 0.01 || dy.abs() > 0.01 {
            // Plain wheel / two-finger trackpad scroll pans the infinite canvas.
            self.pan.0 += dx;
            self.pan.1 += dy;
            cx.notify();
        }
    }

    pub(crate) fn on_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = event.keystroke.key.as_str();
        let mods = &event.keystroke.modifiers;
        let cmd = mods.secondary(cx);

        // If unsaved-close confirmation dialog is open, only Escape cancels it.
        if self.confirm_close {
            if key == "escape" {
                self.confirm_close = false;
                cx.notify();
            }
            return;
        }

        // While typing inside the floating text input or inline TextCard editor, let the Input handle keys.
        if self.text_edit.is_some() {
            if key == "escape" {
                self.cancel_text_edit(window, cx);
            }
            return;
        }
        if self.card_edit.is_some() {
            if key == "escape" {
                self.commit_card_edit(cx);
                self.focus.focus(window, cx);
            }
            return;
        }
        if self.note_picker_open {
            if key == "escape" {
                self.close_note_picker(cx);
                self.focus.focus(window, cx);
            }
            return;
        }

        // Command/Ctrl shortcuts
        if cmd {
            match key {
                "z" if mods.shift => {
                    self.redo(cx);
                    return;
                }
                "z" => {
                    self.undo(cx);
                    return;
                }
                "y" => {
                    self.redo(cx);
                    return;
                }
                "s" => {
                    self.trigger_save(cx);
                    return;
                }
                "0" => {
                    self.reset_or_fit_zoom(cx);
                    return;
                }
                "a" => {
                    self.selected = self.doc.elements.iter().map(|e| e.id).collect();
                    self.sync_style_from_selection();
                    cx.notify();
                    return;
                }
                "c" => {
                    self.copy_selected();
                    return;
                }
                "v" => {
                    self.paste_from_clipboard(cx);
                    return;
                }
                "d" => {
                    self.duplicate_selected(cx);
                    return;
                }
                "g" if mods.shift => {
                    self.ungroup_selected(cx);
                    return;
                }
                "g" => {
                    self.group_selected(cx);
                    return;
                }
                _ => {}
            }
            return;
        }

        if mods.alt {
            return;
        }

        match key {
            "space" => {
                if !self.space_held {
                    self.space_held = true;
                    cx.notify();
                }
            }
            "enter" => {
                if self.selected.len() == 1
                    && let Some(id) = self.selected.first().copied()
                    && let Some(el) = self.doc.get(id)
                {
                    if matches!(el.kind, ElementKind::Text { .. }) {
                        self.open_text_editor_for_existing(id, window, cx);
                    } else if el.kind.is_fillable() {
                        self.open_shape_label_editor(id, window, cx);
                    } else if matches!(el.kind, ElementKind::TextCard { .. }) {
                        self.open_card_editor(id, window, cx);
                    } else if let ElementKind::NoteCard { note_path, .. } = &el.kind
                        && let Some(abs) = self.resolve_note_card_path(note_path)
                    {
                        cx.emit(CanvasEvent::OpenNote(abs));
                    }
                }
            }
            "escape" => {
                if self.drag.is_some() {
                    self.drag = None;
                    self.snap_preview = None;
                    self.smart_guides.clear();
                    cx.notify();
                } else if self.note_picker_open {
                    self.close_note_picker(cx);
                } else if self.context_menu_pos.take().is_some() {
                    cx.notify();
                } else if self.style_popover_open {
                    self.style_popover_open = false;
                    cx.notify();
                } else if !self.selected.is_empty() {
                    self.selected.clear();
                    self.smart_guides.clear();
                    cx.notify();
                } else {
                    self.request_close(cx);
                }
            }
            "delete" | "backspace" => {
                self.delete_selected(cx);
            }
            "1" if mods.shift => {
                self.fit_to_content(cx);
            }
            "!" => {
                self.fit_to_content(cx);
            }
            "v" | "1" => self.set_tool(CanvasTool::Select, cx),
            "h" => self.set_tool(CanvasTool::Hand, cx),
            "p" | "2" => self.set_tool(CanvasTool::Pen, cx),
            "m" | "0" => self.set_tool(CanvasTool::Highlighter, cx),
            "r" | "3" => self.set_tool(CanvasTool::Rect, cx),
            "o" | "4" => self.set_tool(CanvasTool::Ellipse, cx),
            "d" | "5" => self.set_tool(CanvasTool::Diamond, cx),
            "l" | "6" => self.set_tool(CanvasTool::Line, cx),
            "a" | "7" => self.set_tool(CanvasTool::Arrow, cx),
            "t" | "8" => self.set_tool(CanvasTool::Text, cx),
            "c" => self.set_tool(CanvasTool::TextCard, cx),
            "n" if self.host_mode == CanvasHostMode::Embedded => {
                self.toggle_note_picker(window, cx);
            }
            "e" | "9" => self.set_tool(CanvasTool::Eraser, cx),
            _ => {}
        }
    }

    pub(crate) fn on_key_up(
        &mut self,
        event: &KeyUpEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.keystroke.key == "space" && self.space_held {
            self.space_held = false;
            cx.notify();
        }
    }

    // -----------------------------------------------------------------------
    // Tool, Undo/Redo, Selection & Style Mutations
    // -----------------------------------------------------------------------

    pub(crate) fn set_tool(&mut self, tool: CanvasTool, cx: &mut Context<Self>) {
        self.context_menu_pos = None;
        if self.tool != tool {
            self.tool = tool;
            if tool == CanvasTool::Highlighter
                && self.selected.is_empty()
                && self.current_style.stroke == CanvasColor::Ink
            {
                self.current_style.stroke = CanvasColor::Amber;
            }
            if tool != CanvasTool::Select {
                self.hovered_handle = None;
                self.hovered_connector_endpoint = None;
            }
            if !matches!(tool, CanvasTool::Line | CanvasTool::Arrow) {
                self.snap_preview = None;
            }
            cx.notify();
        }
    }

    pub(crate) fn selection_has_group(&self) -> bool {
        self.selected
            .iter()
            .filter_map(|id| self.doc.get(*id))
            .any(|el| el.group_id.is_some())
    }

    pub(crate) fn copy_selected(&mut self) {
        if self.selected.is_empty() {
            return;
        }
        self.clipboard = self
            .doc
            .elements
            .iter()
            .filter(|e| self.selected.contains(&e.id))
            .cloned()
            .collect();
        self.paste_step = 0;
    }

    pub(crate) fn duplicate_selected(&mut self, cx: &mut Context<Self>) {
        if self.selected.is_empty() {
            return;
        }
        self.history.push(self.doc.clone());
        let added = duplicate_elements(
            &mut self.doc,
            &self.selected,
            Vec2::new(GRID_STEP, GRID_STEP),
        );
        if !added.is_empty() {
            self.selected = added;
            self.sync_style_from_selection();
            cx.notify();
        }
    }

    pub(crate) fn paste_from_clipboard(&mut self, cx: &mut Context<Self>) {
        // Prefer an OS clipboard screenshot / copied image file for instant annotation.
        if let Some(item) = cx.read_from_clipboard() {
            for entry in item.entries() {
                match entry {
                    ClipboardEntry::Image(img) => {
                        if self.insert_image_bytes(img.format, img.bytes.clone(), None, cx) {
                            return;
                        }
                    }
                    ClipboardEntry::ExternalPaths(paths) => {
                        let mut inserted_any = false;
                        for (idx, path) in paths.paths().iter().enumerate() {
                            if let Some(fmt) = image_format_for_path(path)
                                && let Ok(bytes) = std::fs::read(path)
                            {
                                let offset =
                                    Vec2::new(idx as f32 * GRID_STEP, idx as f32 * GRID_STEP);
                                let center = self.viewport_center_world() + offset;
                                inserted_any |=
                                    self.insert_image_bytes(fmt, bytes, Some(center), cx);
                            }
                        }
                        if inserted_any {
                            return;
                        }
                    }
                    ClipboardEntry::String(_) => {}
                }
            }
        }

        if self.clipboard.is_empty() {
            return;
        }
        self.paste_step = self.paste_step.saturating_add(1);
        let shift = GRID_STEP * self.paste_step as f32;
        self.history.push(self.doc.clone());
        let added = paste_elements(&mut self.doc, &self.clipboard, Vec2::new(shift, shift));
        if !added.is_empty() {
            self.selected = added;
            self.sync_style_from_selection();
            cx.notify();
        }
    }

    pub(crate) fn on_files_dropped(
        &mut self,
        paths: &ExternalPaths,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.stop_propagation();
        if self.confirm_close {
            return;
        }
        let drop_world = self
            .canvas_bounds
            .get()
            .map(|b| self.screen_to_canvas(b, window.mouse_position()));
        for (idx, path) in paths.paths().iter().enumerate() {
            if path.is_dir() {
                continue;
            }
            let Some(fmt) = image_format_for_path(path) else {
                continue;
            };
            let Ok(bytes) = std::fs::read(path) else {
                continue;
            };
            let target =
                drop_world.map(|p| p + Vec2::new(idx as f32 * GRID_STEP, idx as f32 * GRID_STEP));
            self.insert_image_bytes(fmt, bytes, target, cx);
        }
    }

    fn viewport_center_world(&self) -> Vec2 {
        Vec2::new(-self.pan.0 / self.zoom, -self.pan.1 / self.zoom)
    }

    /// Decodes a raster image, encodes it safely as inline base64 (converting unsupported formats
    /// to PNG), inserts it into the canvas, and selects it for immediate annotation.
    pub(crate) fn insert_image_bytes(
        &mut self,
        format: ImageFormat,
        bytes: Vec<u8>,
        center_world: Option<Vec2>,
        cx: &mut Context<Self>,
    ) -> bool {
        let svg_renderer = cx.svg_renderer();
        let Ok(rendered) = Image::from_bytes(format, bytes.clone()).to_image_data(svg_renderer)
        else {
            return false;
        };
        let dim = rendered.size(0);
        let nat_w = dim.width.0.max(1) as f32;
        let nat_h = dim.height.0.max(1) as f32;

        // Keep PNG/JPEG/WebP bytes verbatim when within the base64 limit; otherwise re-encode
        // decoded RGBA pixels to PNG.
        let (mime, final_bytes) = match format {
            ImageFormat::Png if bytes.len() * 4 / 3 < MAX_IMAGE_BASE64_BYTES => {
                ("image/png".to_owned(), bytes)
            }
            ImageFormat::Jpeg if bytes.len() * 4 / 3 < MAX_IMAGE_BASE64_BYTES => {
                ("image/jpeg".to_owned(), bytes)
            }
            ImageFormat::Webp if bytes.len() * 4 / 3 < MAX_IMAGE_BASE64_BYTES => {
                ("image/webp".to_owned(), bytes)
            }
            _ => match render_image_to_png(&rendered) {
                Some(png) if png.len() * 4 / 3 < MAX_IMAGE_BASE64_BYTES => {
                    ("image/png".to_owned(), png)
                }
                _ => return false,
            },
        };
        let data_base64 = encode_base64(&final_bytes);
        if data_base64.len() > MAX_IMAGE_BASE64_BYTES {
            return false;
        }

        let scale = (MAX_INSERTED_IMAGE_DIM / nat_w.max(nat_h)).min(1.0);
        let w = (nat_w * scale).max(GRID_STEP);
        let h = (nat_h * scale).max(GRID_STEP);
        let center = center_world.unwrap_or_else(|| self.viewport_center_world());
        let raw_origin = Vec2::new(center.x - w * 0.5, center.y - h * 0.5);
        let origin = self.maybe_snap_grid(raw_origin, false);

        self.history.push(self.doc.clone());
        let id = self.doc.push(
            ElementKind::Image {
                origin,
                size: Vec2::new(w, h),
                mime,
                data_base64,
            },
            ElementStyle::default(),
        );
        self.image_cache.insert(id, rendered);
        self.selected = vec![id];
        self.tool = CanvasTool::Select;
        cx.notify();
        true
    }

    pub(crate) fn group_selected(&mut self, cx: &mut Context<Self>) {
        if self.selected.len() < 2 {
            return;
        }
        let snapshot = self.doc.clone();
        if group_elements(&mut self.doc, &self.selected).is_some() {
            self.history.push(snapshot);
            cx.notify();
        }
    }

    pub(crate) fn ungroup_selected(&mut self, cx: &mut Context<Self>) {
        if self.selected.is_empty() {
            return;
        }
        let snapshot = self.doc.clone();
        if ungroup_elements(&mut self.doc, &self.selected) {
            self.history.push(snapshot);
            cx.notify();
        }
    }

    pub(crate) fn align_selected(&mut self, op: AlignOp, cx: &mut Context<Self>) {
        if self.selected.len() < 2 {
            return;
        }
        let snapshot = self.doc.clone();
        if align_elements(&mut self.doc, &self.selected, op) {
            self.history.push(snapshot);
            cx.notify();
        }
    }

    pub(crate) fn distribute_selected(&mut self, op: DistributeOp, cx: &mut Context<Self>) {
        if self.selected.len() < 3 {
            return;
        }
        let snapshot = self.doc.clone();
        if distribute_elements(&mut self.doc, &self.selected, op) {
            self.history.push(snapshot);
            cx.notify();
        }
    }

    pub(crate) fn undo(&mut self, cx: &mut Context<Self>) {
        if self.history.undo(&mut self.doc) {
            self.prune_selection();
            cx.notify();
        }
    }

    pub(crate) fn redo(&mut self, cx: &mut Context<Self>) {
        if self.history.redo(&mut self.doc) {
            self.prune_selection();
            cx.notify();
        }
    }

    fn prune_selection(&mut self) {
        self.selected.retain(|id| self.doc.get(*id).is_some());
        if self.selected.is_empty() {
            self.context_menu_pos = None;
        }
        self.sync_style_from_selection();
    }

    fn erase_at(&mut self, world: Vec2, snapshot_taken: &mut bool) {
        let tol = 8.0 / self.zoom;
        if let Some(hit_id) = hit_test(&self.doc, world, tol) {
            if !*snapshot_taken {
                self.history.push(self.doc.clone());
                *snapshot_taken = true;
            }
            self.doc.remove(hit_id);
            detach_bindings_for_deleted(&mut self.doc, &[hit_id]);
            self.selected.retain(|&id| id != hit_id);
        }
    }

    pub(crate) fn delete_selected(&mut self, cx: &mut Context<Self>) {
        if self.selected.is_empty() {
            return;
        }
        self.history.push(self.doc.clone());
        let to_remove = std::mem::take(&mut self.selected);
        for &id in &to_remove {
            self.doc.remove(id);
        }
        detach_bindings_for_deleted(&mut self.doc, &to_remove);
        self.hovered_handle = None;
        self.context_menu_pos = None;
        self.hovered_connector_endpoint = None;
        self.sync_change_notification(cx);
        cx.notify();
    }

    pub(crate) fn bring_selected_to_front(&mut self, cx: &mut Context<Self>) {
        if self.selected.is_empty() {
            return;
        }
        let snapshot = self.doc.clone();
        let mut changed = false;
        // Preserve relative order among selected elements by walking document order.
        let ordered: Vec<u64> = self
            .doc
            .elements
            .iter()
            .filter(|e| self.selected.contains(&e.id))
            .map(|e| e.id)
            .collect();
        for id in ordered {
            changed |= bring_to_front(&mut self.doc, id);
        }
        if changed {
            self.history.push(snapshot);
            cx.notify();
        }
    }

    pub(crate) fn send_selected_to_back(&mut self, cx: &mut Context<Self>) {
        if self.selected.is_empty() {
            return;
        }
        let snapshot = self.doc.clone();
        let mut changed = false;
        let ordered: Vec<u64> = self
            .doc
            .elements
            .iter()
            .filter(|e| self.selected.contains(&e.id))
            .map(|e| e.id)
            .collect();
        for id in ordered.into_iter().rev() {
            changed |= send_to_back(&mut self.doc, id);
        }
        if changed {
            self.history.push(snapshot);
            cx.notify();
        }
    }

    pub(crate) fn apply_color(&mut self, color: CanvasColor, cx: &mut Context<Self>) {
        self.current_style.stroke = color.clone();
        self.mutate_selected_elements(cx, move |el| {
            el.style.stroke = color.clone();
        });
    }

    pub(crate) fn apply_fill(&mut self, fill: FillStyle, cx: &mut Context<Self>) {
        self.current_style.fill = fill;
        self.mutate_selected_elements(cx, move |el| {
            if el.kind.is_fillable() {
                el.style.fill = fill;
            }
        });
    }

    pub(crate) fn cycle_selected_fill(&mut self, cx: &mut Context<Self>) {
        let all = FillStyle::ALL;
        let idx = all
            .iter()
            .position(|&f| f == self.current_style.fill)
            .unwrap_or(0);
        let next = all[(idx + 1) % all.len()];
        self.apply_fill(next, cx);
    }

    pub(crate) fn apply_corner_radius(&mut self, radius: CornerRadius, cx: &mut Context<Self>) {
        self.current_radius = radius;
        self.mutate_selected_elements(cx, move |el| {
            if let ElementKind::Rect { radius: r, .. } = &mut el.kind {
                *r = radius;
            }
        });
    }

    pub(crate) fn cycle_selected_radius(&mut self, cx: &mut Context<Self>) {
        let all = CornerRadius::ALL;
        let idx = all
            .iter()
            .position(|&r| r == self.current_radius)
            .unwrap_or(0);
        let next = all[(idx + 1) % all.len()];
        self.apply_corner_radius(next, cx);
    }

    pub(crate) fn apply_stroke_width(&mut self, width: StrokeWidth, cx: &mut Context<Self>) {
        self.current_style.stroke_width = width;
        self.mutate_selected_elements(cx, move |el| {
            el.style.stroke_width = width;
        });
    }

    pub(crate) fn apply_stroke_style(&mut self, style: StrokeStyle, cx: &mut Context<Self>) {
        self.current_style.stroke_style = style;
        self.mutate_selected_elements(cx, move |el| {
            el.style.stroke_style = style;
        });
    }

    pub(crate) fn apply_start_head(&mut self, head: ArrowHead, cx: &mut Context<Self>) {
        self.current_start_head = head;
        self.mutate_selected_elements(cx, move |el| {
            if let ElementKind::Connector { start_head, .. } = &mut el.kind {
                *start_head = head;
            }
        });
    }

    pub(crate) fn apply_end_head(&mut self, head: ArrowHead, cx: &mut Context<Self>) {
        self.current_end_head = head;
        self.mutate_selected_elements(cx, move |el| {
            if let ElementKind::Connector { end_head, .. } = &mut el.kind {
                *end_head = head;
            }
        });
    }

    pub(crate) fn cycle_start_head(&mut self, cx: &mut Context<Self>) {
        let all = ArrowHead::ALL;
        let idx = all
            .iter()
            .position(|&h| h == self.current_start_head)
            .unwrap_or(0);
        self.apply_start_head(all[(idx + 1) % all.len()], cx);
    }

    pub(crate) fn cycle_end_head(&mut self, cx: &mut Context<Self>) {
        let all = ArrowHead::ALL;
        let idx = all
            .iter()
            .position(|&h| h == self.current_end_head)
            .unwrap_or(0);
        self.apply_end_head(all[(idx + 1) % all.len()], cx);
    }

    pub(crate) fn apply_opacity(&mut self, opacity: f32, cx: &mut Context<Self>) {
        let clamped = opacity.clamp(0.1, 1.0);
        self.current_style.opacity = clamped;
        self.mutate_selected_elements(cx, move |el| {
            el.style.opacity = clamped;
        });
    }

    fn mutate_selected_elements(
        &mut self,
        cx: &mut Context<Self>,
        mut f: impl FnMut(&mut CanvasElement),
    ) {
        if self.selected.is_empty() {
            cx.notify();
            return;
        }
        let snapshot = self.doc.clone();
        for id in &self.selected {
            if let Some(el) = self.doc.get_mut(*id) {
                f(el);
            }
        }
        if self.doc != snapshot {
            self.history.push(snapshot);
        }
        self.sync_change_notification(cx);
        cx.notify();
    }

    /// Synchronizes active toolbar style state to the first selected element, if any.
    pub(crate) fn sync_style_from_selection(&mut self) {
        let Some(first_id) = self.selected.first().copied() else {
            return;
        };
        let Some(el) = self.doc.get(first_id) else {
            return;
        };
        self.current_style = el.style.clone();
        match el.kind {
            ElementKind::Rect { radius, .. } => {
                self.current_radius = radius;
            }
            ElementKind::Connector {
                start_head,
                end_head,
                ..
            } => {
                self.current_start_head = start_head;
                self.current_end_head = end_head;
            }
            _ => {}
        }
    }

    // -----------------------------------------------------------------------
    // Floating Text Input (native Chinese IME via gpui-kit InputState)
    // -----------------------------------------------------------------------

    fn open_text_editor_new(&mut self, origin: Vec2, window: &mut Window, cx: &mut Context<Self>) {
        self.spawn_text_editor(
            TextEditSeed {
                target: TextEditTarget::NewText,
                origin,
                initial_text: String::new(),
                font_size: DEFAULT_FONT_SIZE,
                align: TextAlign::Left,
                style: self.current_style.clone(),
            },
            window,
            cx,
        );
    }

    fn open_text_editor_for_existing(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(el) = self.doc.get(id).cloned() else {
            return;
        };
        let ElementKind::Text {
            origin,
            content,
            font_size,
            align,
        } = el.kind
        else {
            return;
        };
        self.spawn_text_editor(
            TextEditSeed {
                target: TextEditTarget::ExistingText(id),
                origin,
                initial_text: content,
                font_size,
                align,
                style: el.style,
            },
            window,
            cx,
        );
    }

    pub(crate) fn open_shape_label_editor(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(el) = self.doc.get(id).cloned() else {
            return;
        };
        if !el.kind.is_fillable() {
            return;
        }
        let center = element_bounds(&el).center();
        self.spawn_text_editor(
            TextEditSeed {
                target: TextEditTarget::ShapeLabel(id),
                origin: center,
                initial_text: el.label.unwrap_or_default(),
                font_size: SHAPE_LABEL_FONT_SIZE,
                align: TextAlign::Center,
                style: el.style,
            },
            window,
            cx,
        );
    }

    fn spawn_text_editor(
        &mut self,
        seed: TextEditSeed,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = cx.new(|cx| InputState::new(window, cx));
        input.update(cx, |state, cx| {
            if !seed.initial_text.is_empty() {
                state.set_value(seed.initial_text, window, cx);
            }
            state.focus(window, cx);
        });
        let sub =
            cx.subscribe_in(
                &input,
                window,
                |this, _, event: &InputEvent, window, cx| match event {
                    InputEvent::PressEnter { secondary, shift } if !secondary && !shift => {
                        this.commit_text_edit(cx);
                        this.focus.focus(window, cx);
                    }
                    InputEvent::Blur => {
                        this.commit_text_edit(cx);
                    }
                    _ => {}
                },
            );
        self.text_edit = Some(TextEditState {
            target: seed.target,
            origin: seed.origin,
            font_size: seed.font_size,
            align: seed.align,
            style: seed.style,
            input,
            _sub: sub,
        });
        self.sync_change_notification(cx);
        cx.notify();
    }

    pub(crate) fn commit_text_edit(&mut self, cx: &mut Context<Self>) {
        let Some(edit) = self.text_edit.take() else {
            return;
        };
        let raw = edit.input.read(cx).value().to_string();
        let trimmed = raw.trim();

        match edit.target {
            TextEditTarget::ExistingText(id) => {
                if trimmed.is_empty() {
                    if self.doc.get(id).is_some() {
                        self.history.push(self.doc.clone());
                        self.doc.remove(id);
                        self.selected.retain(|&s| s != id);
                    }
                } else if let Some(el) = self.doc.get(id)
                    && let ElementKind::Text { content, .. } = &el.kind
                    && content != &raw
                {
                    self.history.push(self.doc.clone());
                    if let Some(el_mut) = self.doc.get_mut(id)
                        && let ElementKind::Text { content, .. } = &mut el_mut.kind
                    {
                        *content = raw;
                    }
                }
            }
            TextEditTarget::ShapeLabel(id) => {
                let next_label = (!trimmed.is_empty()).then_some(raw);
                if let Some(el) = self.doc.get(id)
                    && el.label != next_label
                {
                    self.history.push(self.doc.clone());
                    if let Some(el_mut) = self.doc.get_mut(id) {
                        el_mut.label = next_label;
                    }
                }
            }
            TextEditTarget::NewText => {
                if !trimmed.is_empty() {
                    self.history.push(self.doc.clone());
                    let id = self.doc.push(
                        ElementKind::Text {
                            origin: edit.origin,
                            content: raw,
                            font_size: edit.font_size,
                            align: edit.align,
                        },
                        edit.style,
                    );
                    self.selected = vec![id];
                }
            }
        }
        self.sync_change_notification(cx);
        cx.notify();
    }

    pub(crate) fn cancel_text_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.text_edit.take().is_some() {
            self.focus.focus(window, cx);
            cx.notify();
        }
    }

    /// Opens the inline multi-line editor over an existing [`ElementKind::TextCard`].
    pub(crate) fn open_card_editor(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(el) = self.doc.get(id).cloned() else {
            return;
        };
        let ElementKind::TextCard { title, body, .. } = el.kind else {
            return;
        };
        let title_input = cx
            .new(|cx| InputState::new(window, cx).placeholder(tr("canvas_card_title_placeholder")));
        let body_input = cx.new(|cx| {
            TextareaState::new(window, cx).placeholder(tr("canvas_card_body_placeholder"))
        });
        title_input.update(cx, |state, cx| {
            if !title.is_empty() {
                state.set_value(title.clone(), window, cx);
            }
            if title.is_empty() && body.is_empty() {
                state.focus(window, cx);
            }
        });
        body_input.update(cx, |state, cx| {
            if !body.is_empty() {
                state.set_value(body.clone(), window, cx);
            }
            if !title.is_empty() || !body.is_empty() {
                state.focus(window, cx);
            }
        });
        let body_for_enter = body_input.clone();
        let title_sub = cx.subscribe_in(
            &title_input,
            window,
            move |_this, _, event: &InputEvent, window, cx| {
                if matches!(
                    event,
                    InputEvent::PressEnter {
                        secondary: false,
                        shift: false
                    }
                ) {
                    body_for_enter.update(cx, |state, cx| state.focus(window, cx));
                }
            },
        );
        let body_sub = cx.subscribe(&body_input, |_this, _, _event: &InputEvent, _cx| {});
        self.card_edit = Some(CardEditState {
            element_id: id,
            title_input,
            body_input,
            _title_sub: title_sub,
            _body_sub: body_sub,
        });
        cx.notify();
    }

    /// Commits any pending inline [`ElementKind::TextCard`] title/body edits as one undoable step.
    pub(crate) fn commit_card_edit(&mut self, cx: &mut Context<Self>) {
        let Some(edit) = self.card_edit.take() else {
            return;
        };
        let next_title = edit.title_input.read(cx).value().to_string();
        let next_body = edit.body_input.read(cx).value().to_string();
        let changed = self.doc.get(edit.element_id).is_some_and(|el| {
            matches!(
                &el.kind,
                ElementKind::TextCard { title, body, .. }
                    if title != &next_title || body != &next_body
            )
        });
        if changed {
            self.history.push(self.doc.clone());
            if let Some(el) = self.doc.get_mut(edit.element_id)
                && let ElementKind::TextCard { title, body, .. } = &mut el.kind
            {
                *title = next_title;
                *body = next_body;
            }
            self.sync_change_notification(cx);
        }
        cx.notify();
    }
}

struct TextEditSeed {
    target: TextEditTarget,
    origin: Vec2,
    initial_text: String,
    font_size: f32,
    align: TextAlign,
    style: ElementStyle,
}

fn image_format_for_path(path: &std::path::Path) -> Option<ImageFormat> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "png" => Some(ImageFormat::Png),
        "jpg" | "jpeg" => Some(ImageFormat::Jpeg),
        "webp" => Some(ImageFormat::Webp),
        "bmp" => Some(ImageFormat::Bmp),
        "gif" => Some(ImageFormat::Gif),
        _ => None,
    }
}

fn render_image_to_png(rendered: &gpui::RenderImage) -> Option<Vec<u8>> {
    let bytes = rendered.as_bytes(0)?;
    let dim = rendered.size(0);
    let width = u32::try_from(dim.width.0).ok()?;
    let height = u32::try_from(dim.height.0).ok()?;
    if width == 0 || height == 0 {
        return None;
    }
    let mut rgba = Vec::with_capacity(bytes.len());
    for px_bgra in bytes.as_chunks::<4>().0 {
        let a = px_bgra[3];
        if a == 0 {
            rgba.extend_from_slice(&[0, 0, 0, 0]);
        } else if a == 255 {
            rgba.extend_from_slice(&[px_bgra[2], px_bgra[1], px_bgra[0], 255]);
        } else {
            let af = f32::from(a) / 255.0;
            let r = (f32::from(px_bgra[2]) / af).round().clamp(0.0, 255.0) as u8;
            let g = (f32::from(px_bgra[1]) / af).round().clamp(0.0, 255.0) as u8;
            let b = (f32::from(px_bgra[0]) / af).round().clamp(0.0, 255.0) as u8;
            rgba.extend_from_slice(&[r, g, b, a]);
        }
    }
    let mut png = Vec::new();
    PngEncoder::new(&mut png)
        .write_image(&rgba, width, height, ColorType::Rgba8.into())
        .ok()?;
    Some(png)
}

/// Constrains `current` to form a square/circle relative to `start`.
fn constrain_square(start: Vec2, current: Vec2) -> Vec2 {
    let dx = current.x - start.x;
    let dy = current.y - start.y;
    let side = dx.abs().max(dy.abs());
    let sx = if dx < 0.0 { -1.0 } else { 1.0 };
    let sy = if dy < 0.0 { -1.0 } else { 1.0 };
    Vec2::new(start.x + sx * side, start.y + sy * side)
}

/// Snaps vector `(current - start)` to the nearest 45-degree increment preserving length.
fn constrain_angle_45(start: Vec2, current: Vec2) -> Vec2 {
    let d = current - start;
    let len = d.length();
    if len <= 1e-4 {
        return current;
    }
    let angle = d.y.atan2(d.x);
    let snapped = (angle / FRAC_PI_4).round() * FRAC_PI_4;
    Vec2::new(start.x + len * snapped.cos(), start.y + len * snapped.sin())
}

/// Offset of a resize handle on the padded selection frame relative to the logical element edge.
fn handle_pad_offset(handle: ResizeHandle, pad: f32) -> Vec2 {
    match handle {
        ResizeHandle::Nw => Vec2::new(-pad, -pad),
        ResizeHandle::N => Vec2::new(0.0, -pad),
        ResizeHandle::Ne => Vec2::new(pad, -pad),
        ResizeHandle::E => Vec2::new(pad, 0.0),
        ResizeHandle::Se => Vec2::new(pad, pad),
        ResizeHandle::S => Vec2::new(0.0, pad),
        ResizeHandle::Sw => Vec2::new(-pad, pad),
        ResizeHandle::W => Vec2::new(-pad, 0.0),
    }
}

/// Keeps grid-snapped closed shapes aligned to [`GRID_STEP`] with a minimum size of one cell.
fn snap_resized_shape_to_grid(el: &mut CanvasElement) {
    if el.kind.is_fillable() {
        let snapped = snap_rect(element_bounds(el), GRID_STEP, GRID_STEP);
        match &mut el.kind {
            ElementKind::Rect { origin, size, .. }
            | ElementKind::Ellipse { origin, size }
            | ElementKind::Diamond { origin, size } => {
                *origin = Vec2::new(snapped.x, snapped.y);
                *size = Vec2::new(snapped.w, snapped.h);
            }
            _ => {}
        }
    }
}

/// Remaps an element proportionally when resizing a multi-element selection from `old_rect` to `new_rect`.
fn remap_element_between_rects(
    orig: &CanvasElement,
    old_rect: RectF,
    new_rect: RectF,
) -> CanvasElement {
    let old = old_rect.normalized();
    let new = new_rect.normalized();
    let map_pt = |p: Vec2| -> Vec2 {
        let nx = if old.w > 1e-4 {
            new.x + ((p.x - old.x) / old.w) * new.w
        } else {
            new.x + new.w * 0.5
        };
        let ny = if old.h > 1e-4 {
            new.y + ((p.y - old.y) / old.h) * new.h
        } else {
            new.y + new.h * 0.5
        };
        Vec2::new(nx, ny)
    };
    let sx = if old.w > 1e-4 { new.w / old.w } else { 1.0 };
    let sy = if old.h > 1e-4 { new.h / old.h } else { 1.0 };

    let mut out = orig.clone();
    match &mut out.kind {
        ElementKind::Rect { origin, size, .. }
        | ElementKind::Ellipse { origin, size }
        | ElementKind::Diamond { origin, size }
        | ElementKind::Image { origin, size, .. } => {
            let r = RectF::new(origin.x, origin.y, size.x, size.y).normalized();
            *origin = map_pt(Vec2::new(r.x, r.y));
            *size = Vec2::new((r.w * sx).max(1.0), (r.h * sy).max(1.0));
        }
        ElementKind::NoteCard { origin, size, .. } | ElementKind::TextCard { origin, size, .. } => {
            let r = RectF::new(origin.x, origin.y, size.x, size.y).normalized();
            *origin = map_pt(Vec2::new(r.x, r.y));
            *size = Vec2::new(
                (r.w * sx).max(CARD_MIN_WIDTH),
                (r.h * sy).max(CARD_MIN_HEIGHT),
            );
        }
        ElementKind::Connector { start, end, .. } => {
            *start = map_pt(*start);
            *end = map_pt(*end);
        }
        ElementKind::Freehand { points } | ElementKind::Highlighter { points } => {
            for p in points {
                *p = map_pt(*p);
            }
        }
        ElementKind::Text {
            origin, font_size, ..
        } => {
            *origin = map_pt(*origin);
            *font_size = (*font_size * sy).clamp(8.0, 144.0);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use diana_core::canvas::element_bounds;

    #[test]
    fn shift_constraints_lock_squares_and_45_degree_angles() {
        let sq = constrain_square(Vec2::new(10.0, 20.0), Vec2::new(50.0, 35.0));
        assert!((sq.x - 50.0).abs() < 1e-4);
        assert!((sq.y - 60.0).abs() < 1e-4);

        let snapped = constrain_angle_45(Vec2::new(0.0, 0.0), Vec2::new(100.0, 10.0));
        assert!((snapped.y).abs() < 1e-3);
        assert!(snapped.x > 99.0);

        let diag = constrain_angle_45(Vec2::new(0.0, 0.0), Vec2::new(100.0, 90.0));
        assert!((diag.x - diag.y).abs() < 1e-3);
    }

    #[test]
    fn multi_element_remap_scales_proportionally() {
        let orig = CanvasElement::new(
            1,
            ElementKind::Rect {
                origin: Vec2::new(10.0, 20.0),
                size: Vec2::new(40.0, 20.0),
                radius: CornerRadius::Medium,
            },
            ElementStyle::default(),
        );
        let old = RectF::new(0.0, 0.0, 100.0, 100.0);
        let new = RectF::new(0.0, 0.0, 200.0, 50.0);
        let mapped = remap_element_between_rects(&orig, old, new);
        let b = element_bounds(&mapped);
        assert!((b.x - 20.0).abs() < 1e-3);
        assert!((b.y - 10.0).abs() < 1e-3);
        assert!((b.w - 80.0).abs() < 1e-3);
        assert!((b.h - 10.0).abs() < 1e-3);
    }
}
